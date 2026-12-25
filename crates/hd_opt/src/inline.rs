//! The inliner (`docs/compiler/tir-v2.md`, "The inliner"): before the
//! ownership passes, each call of a small function is copied into its
//! caller, the callee's own calls copied first in a release build. It
//! rewrites TIR and reads the program only through [`OptEnv`], which
//! the driver implements; [`bottom_up`] is the call-graph order a release
//! build owns bodies in, callees first.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::future::Future;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

mod flag_fields;

use crate::structure_specialize::{GeneratedHandle, Traversal};
use hd_base::{DefId, Hash128, HashMap, HashSet, LocalId, SliceSort, StableHasher};
use hd_mono::ProgramEnv;
use hd_tir::inline::RowCost;
use hd_tir::inline::Site;
use hd_tir::ir::{Body, Callee, LocalStores, Proj, Ref, Tag, local_flags, place, ref_word};
use hd_tir::replay::{Put, pass, remade};
use hd_types::{InternPool, Ty, TyData, TyList};

// The thresholds are LLVM's InlineCost model in the backend's units, a
// Wasm instruction (`hd_wasm::cost`). A copy is made at a site when its
// price (`hd_tir::inline::lowered_size`) is at most the site's threshold
// ([`site_threshold`]).

/// What LLVM's inline cost charges one IR instruction:
/// `InlineConstants::InstrCost` (`InlineCost.h`).
const INSTR_COST: usize = 5;

/// The Wasm instructions one LLVM IR instruction lowers to, which turns
/// LLVM's thresholds into this backend's units: the bench programs' Rust
/// ports, `rustc -O` to `wasm32` IR and `llc -O2`, lower 17,850 IR
/// instructions in 154 functions to 35,487 Wasm instructions (1.99; the
/// per-function geomean is 1.96). A Wasm operand is a `local.get`, where
/// an IR operand is free.
const WASM_PER_IR_INSTRUCTION: usize = 2;

/// LLVM's threshold `llvm` (in `INSTR_COST` units per IR instruction) in
/// Wasm instructions.
const fn wasm_threshold(llvm: usize) -> usize {
    llvm * WASM_PER_IR_INSTRUCTION / INSTR_COST
}

/// The threshold at an ordinary site: LLVM's default,
/// `-inline-threshold` 225 (`InlineCost.cpp`, `DefaultThreshold`).
pub const INLINE_THRESHOLD: usize = wasm_threshold(225);

/// The threshold at a site of a function marked `@inline` or
/// `@inline(.Auto)`, and of a shared-input reader: LLVM's
/// `-inlinehint-threshold` 325 (`InlineCost.cpp`, `HintThreshold`).
pub const HINT_THRESHOLD: usize = wasm_threshold(325);

/// The threshold at a locally hot site, one that runs at least
/// [`HOT_RELATIVE_FREQUENCY`] times per entry of its caller: LLVM's
/// `-locally-hot-callsite-threshold` 525 (`InlineCost.cpp`). It is the
/// most any site allows.
pub const LOCALLY_HOT_THRESHOLD: usize = wasm_threshold(525);

/// The threshold at a cold site, one in an arm that ends in a call that
/// never returns: LLVM's `-inline-cold-callsite-threshold` 45
/// (`InlineCost.cpp`, `ColdCallSiteThreshold`).
pub const COLD_SITE_THRESHOLD: usize = wasm_threshold(45);

/// What a call left in a copy costs past its own instructions: LLVM's
/// `-inline-call-penalty` 25 (`InlineCost.cpp`, `CallPenalty`, which
/// `InlineCostCallAnalyzer::onLoweredCall` adds "for merely making the
/// call"): the caller's values live across it must sit in callee-saved
/// registers or spill, so a copy that brings calls into its caller adds
/// register pressure there.
pub const CALL_PENALTY: usize = wasm_threshold(25);

/// The backend's row costs ([`RowCost`]) with [`CALL_PENALTY`] on each
/// row that stays a call ([`RowCost::lowers_to_call`]): the price the inliner
/// holds a copy to, as LLVM's `CallAnalyzer` adds `CallPenalty` to the
/// target's instruction cost.
pub struct Priced<'a>(pub &'a dyn RowCost);

impl RowCost for Priced<'_> {
    fn row(&self, body: &Body, i: usize, labelled: bool) -> usize {
        self.0.row(body, i, labelled)
            + if self.0.lowers_to_call(body, i) {
                CALL_PENALTY
            } else {
                0
            }
    }

    fn slot_access(&self, body: &Body, i: usize) -> usize {
        self.0.slot_access(body, i)
    }

    fn lowers_to_call(&self, body: &Body, i: usize) -> bool {
        self.0.lowers_to_call(body, i)
    }
}

/// The threshold at every site in a function marked `@cold`: LLVM's
/// `OptSizeThreshold` 75 (`InlineConstants.h`, `-inlineoptsize-threshold`
/// in `InlineCost.cpp`), the limit for a caller compiled for size, which
/// no hot site raises.
pub const OPT_SIZE_THRESHOLD: usize = wasm_threshold(75);

/// How many times per entry of its caller a site must run to be locally
/// hot: LLVM's `-hot-callsite-rel-freq` 60 (`InlineCost.cpp`,
/// `HotCallSiteRelFreq`).
const HOT_RELATIVE_FREQUENCY: u64 = 60;

/// The runs of a loop's body per entry of the loop, as LLVM's static
/// block frequencies estimate one with no profile: a loop branch is taken
/// with weight 124 against 4 (`BranchProbabilityInfo.cpp`,
/// `LBH_TAKEN_WEIGHT` and `LBH_NONTAKEN_WEIGHT`), 32 runs per entry.
const LOOP_TRIP_ESTIMATE: u64 = 32;

/// What one copy may add to its caller's metadata (records, locals,
/// constants and strings), whatever its price, so that many literal
/// rows cannot multiply by sites.
pub const COPY_METADATA_BUDGET: usize = 1024;

/// The arguments of call `c` of `body` that lend a caller's local slot, a
/// mask by argument index: a `Ref` of a local or of a part of one, with
/// no dereference, which the copy's splice names in place
/// ([`hd_tir::inline::slot_params`] decides whether scalar replacement
/// can take each apart).
fn slot_arguments(body: &Body, c: usize) -> u64 {
    let mut mask = 0;
    for (k, &arg) in body.call_args(c).iter().enumerate().take(64) {
        let Some(r) = Ref(arg).as_inst() else {
            continue;
        };
        let r = r.0 as usize;
        if body.tags[r] == Tag::Ref {
            let v = body.view(body.data[r][0]);
            if matches!(v.root, hd_tir::ir::Root::Local(_)) && v.derefs(body) == 0 {
                mask |= 1 << k;
            }
        }
    }
    mask
}

/// Reconsider an over-budget borrower only when a producer of one
/// of its slots actually inlines. Each argument adds at most one edge.
/// A copied initializer can expose fields just as a scalar writer can.
fn lent_producers<'a>(
    body: &'a Body,
    call: usize,
    index: &'a hd_tir::ir::FieldStores,
) -> impl Iterator<Item = usize> + 'a {
    body.call_args(call)
        .iter()
        .take(64)
        .filter_map(move |&arg| {
            let lend = Ref(arg).as_inst()?.0 as usize;
            if body.tags[lend] != Tag::Ref {
                return None;
            }
            Some(index.lent_initializer(body, lend)? as usize)
        })
}

/// The constant fields of the slots call `c` of `body` lends whole, when
/// the call is made ([`hd_tir::ir::FieldStores::lent_fields`]).
fn slot_fields(
    body: &Body,
    c: usize,
    lends: &hd_tir::ir::FieldStores,
) -> Vec<hd_tir::inline::SlotField> {
    let mut out = Vec::new();
    for (k, &arg) in body.call_args(c).iter().enumerate() {
        let Some(r) = Ref(arg).as_inst() else {
            continue;
        };
        if body.tags[r.0 as usize] != Tag::Ref {
            continue;
        }
        for &(field, word) in lends.lent_fields(body, r.0 as usize) {
            if let Some(at) = word.checked_sub(Ref::CONST_BIT)
                && let Some(&(ty, bits)) = body.consts.get(at as usize)
            {
                out.push(hd_tir::inline::SlotField {
                    param: hd_tir::ir::u32_of(k),
                    field,
                    ty,
                    bits,
                });
            }
        }
    }
    out
}

/// The constants call `c` of `body` passes, by argument index: what
/// the inliner's `simplify_given` substitutes into the site's copy.
fn site_constants(body: &Body, c: usize) -> Vec<(u32, Ty, u64)> {
    body.call_args(c)
        .iter()
        .enumerate()
        .filter_map(|(k, &arg)| {
            let at = arg.checked_sub(Ref::CONST_BIT)?;
            let &(ty, bits) = body.consts.get(at as usize)?;
            Some((u32::try_from(k).ok()?, ty, bits))
        })
        .collect()
}

/// The most times one body's calls are copied in a release build: what a
/// round's copies call is copied in the next.
const MAX_ROUNDS: usize = 4;

/// A declaration's inlining choice, decoded by the driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineHint {
    /// No decorator: use the compiler's ordinary profile-dependent rule.
    #[default]
    Default,
    /// Prefer a copy in every build, up to [`HINT_THRESHOLD`].
    Auto,
    /// Automatic binding of several shared inputs on local-reader targets.
    Shared,
    /// The only direct call of a private loop, in the named caller.
    Single(DefId),
    /// Require a copy at every statically known call.
    Always,
    /// Keep every call as a call.
    Never,
}

/// Counted work of one trampoline, independent of elapsed time or native stack.
#[derive(Clone, Copy, Debug, Default)]
pub struct InlineWork {
    pub preparations: usize,
    /// Prepared copies given their instance's cleanup ([`OptEnv::simplify`]).
    pub simplified: usize,
    pub polls: usize,
    pub rows: usize,
    pub ancestor_queries: usize,
    pub depth: usize,
}

/// Group the lazy body keys once. Decode a module for this query only
/// if one of its functions is a candidate.
#[derive(Default)]
pub struct ModuleUses {
    pub bodies: Vec<Hash128>,
    pub callers: std::sync::OnceLock<HashMap<Hash128, DefId>>,
}

/// What the inliner reads of the program beyond collection's view: the
/// driver's tables, its decoded bodies and the backend's layout facts.
pub trait OptEnv: ProgramEnv + RowCost + hd_mono::facts::SourceEnv {
    /// Number of logical alternatives, independent of layout.
    fn logical_variants(&self, _ty: Ty) -> Option<usize> {
        None
    }

    /// Accumulate this trampoline's work in the run's existing counters.
    fn inline_work(&self, work: InlineWork);
    /// The run's type pool.
    fn pool(&self) -> &InternPool;
    /// The run's [`Memo`] in a release build; `None` in a dev build,
    /// which copies hinted callees (including shared-input readers) and remembers no copy.
    fn memo(&self) -> Option<&Memo>;
    /// Release reuse of inlined bodies (#2826): opens a frame of what the
    /// inliner reads of the program (checked bodies, summaries) until the
    /// matching [`OptEnv::reads_close`]. Frames nest as the trampoline's
    /// copies do: a copy's preparation is one.
    fn reads_open(&self) {}
    /// Closes the innermost frame, which the enclosing one takes in too:
    /// its reads, encoded; `None` where they cannot be stored.
    fn reads_close(&self) -> CopyReads {
        None
    }
    /// Notes `reads`, those of a copy or a solve the memo answers from, in
    /// the innermost frame: a caller of a remembered copy read them too.
    fn reads_note(&self, _reads: &CopyReads) {}
    /// Notes reads of the checked bodies of `defs` in the innermost frame.
    fn reads_bodies(&self, _defs: &[DefId]) {}
    /// The declaration's inlining choice (`annot.inline.*`).
    fn inline_hint(&self, def: DefId) -> InlineHint;
    /// Whether `def` is a method of a derived implementation: a
    /// `by Structure` template or derivation, or an `@derive`.
    fn derived_method(&self, def: DefId) -> bool;
    /// The declared parameter types of `def`, as written, whether it
    /// suspends, and whether it has a requirement row; `None` for a body
    /// without a signature (a module's init).
    fn signature(&self, def: DefId) -> Option<(Vec<Ty>, bool, bool)>;
    /// The declared result type of `def`, as written; `None` for a body
    /// without a signature.
    fn result(&self, def: DefId) -> Option<Ty>;
    /// The checker's body of `def`, decoded once per run, and its hash.
    fn checked_body(&self, def: DefId) -> Option<&(Body, Hash128)>;
    /// A fresh decoding of the checker's body of `def`, as
    /// [`OptEnv::checked_body`] gives it, for a caller to change.
    fn fresh_body(&self, def: DefId) -> Option<Body>;
    /// Whether a value of type `t`, which names no parameter, is a
    /// reference in the backend's layout.
    fn reference(&self, t: Ty) -> bool;
    /// Whether a value of type `t` holds a count or a Drop hook, as the
    /// ownership passes track it; an open type may.
    fn counted_value(&self, t: Ty) -> bool;
    /// Whether the closed layout is Memory and contains a Memory field.
    fn memory_value(&self, t: Ty) -> (bool, bool);
    /// The item and type arguments a trait call chosen as an impl runs;
    /// `None` for any other call.
    fn impl_target(&self, callee: &Callee) -> Option<(DefId, TyList)>;
    /// The impl of `trait_` at a concrete receiver and trait arguments, as
    /// collection selects it; `None` for an open type or a compiler-supplied
    /// implementation.
    fn select_impl(&self, trait_: DefId, self_ty: Ty, targs: TyList) -> Option<DefId>;
    /// What a bound's trait call at a concrete receiver and trait
    /// arguments runs, as collection selects it: an impl or a
    /// compiler-supplied implementation; `None` for an open type or a
    /// trait value (`hd_tir::inline::rechoose`).
    fn select_choice(
        &self,
        trait_: DefId,
        self_ty: Ty,
        targs: TyList,
    ) -> Option<hd_tir::inline::Chosen>;
    /// The referent of a reference of type `t` that an inlined copy may
    /// take by value (`hd_layout::facts::lent_referent`, counted parts
    /// allowed), in every build (#1151, #1167). The environment also
    /// proves that the referent may be copied: its small layout alone
    /// does not prove that. `None` keeps a reader's reference instead.
    fn lent_referent(&self, t: Ty) -> Option<Ty>;

    /// Whether `t` names a type parameter, an associated type or an opaque
    /// type, which an instance decides.
    fn is_open(&self, t: Ty) -> bool {
        let types = self.pool().types();
        types.has_param(t) || types.has_assoc(t) || types.has_opaque(t)
    }

    /// Give each settled copy the same argument representation before
    /// pricing and binding. Keep the operation a call in both pipelines.
    fn promote_inputs(&self, body: &mut Body) -> Result<bool, String> {
        hd_tir::own::promote::promote_inputs(body, &|c| self.call_reads(c), &|t| {
            // Method selection can reveal a receiver before its operand
            // types are substituted. Layout is valid only for closed inputs.
            if t == Ty::POISON || self.is_open(t) {
                return None;
            }
            self.lent_referent(t)
                .filter(|&target| !self.counted_value(target))
        })
    }

    /// The referent of a reference of type `t` that holds a value with a
    /// `std.rt.Drop` (`hd_layout::facts::rooted_referent`): an inlined copy
    /// never takes it by value; it keeps the reference in release, and in
    /// dev the call stays a call.
    fn rooted_referent(&self, t: Ty) -> Option<Ty>;
    /// Whether the referent of a reference of type `t`, one
    /// [`OptEnv::lent_referent`] gives, holds a counted part.
    fn counted_referent(&self, t: Ty) -> bool;
    /// Whether a call of `callee` may write memory its caller reaches: the
    /// callee's resolved effects, the least fixed point of its checked
    /// body's write equations over the calls below it, a compiler-supplied
    /// operation's declared semantics, and the declaration's conservative
    /// answer for the rest. A function of the program, never of how far
    /// another walk got, so every thread count inlines alike (#3037).
    fn call_may_write(&self, callee: &Callee) -> bool;
    /// Target cost of a call boundary which an inline copy cannot remove,
    /// in the same units as the automatic body budgets.
    fn retained_call_cost(&self, callee: &Callee) -> usize;
    /// Whether the pipeline holds `const_fold` (#1518): a copy whose only
    /// effect is one known result is copied as that result
    /// (`hd_mono::defaults::collapse`), whatever its size.
    fn const_fold(&self) -> bool;
    /// Whether the pipeline holds `local_readers` (#2971), a cost policy
    /// of the target engine as LLVM's inliner asks `TargetTransformInfo`:
    /// a reader whose result holds a count may read through an element
    /// at a call whose argument lends a local place
    /// (`uncounted_lends`), and a reader of local references
    /// may copy up to its site's threshold. The TIR it makes is
    /// the same for every engine.
    fn local_readers(&self) -> bool;
    /// Whether `def` is a freeing allocator entry (`@allocator(.Free)`):
    /// its declaration says every write it makes is to the block it
    /// frees, a fact about each write inside its body that a copy has
    /// nowhere to carry, so the entry stays a call, as LLVM keeps `free`
    /// one. A `.Fresh` entry copies: its fact is about its result, which
    /// ownership reads from the copy's scope (`hd_tir::own`'s
    /// `copied_allocator`).
    fn frees(&self, def: DefId) -> bool {
        let _ = def;
        false
    }
    /// Only fresh allocations supply independent storage. A deallocator
    /// also passes the inlining barrier, but never starts a new object.
    fn fresh_allocator(&self, _def: DefId) -> bool {
        false
    }

    /// Whether `def` is marked `@cold`: its own calls are priced as a
    /// function compiled for size prices them ([`OPT_SIZE_THRESHOLD`]).
    fn cold_item(&self, def: DefId) -> bool {
        let _ = def;
        false
    }
    /// The release folds an instance's own body takes before the inliner
    /// (generated structure traversals, declaration facts), applied to a
    /// copy; returns its hash, the same one when nothing changed.
    fn prepare_copy(&self, body: &mut Body, hash: Hash128) -> Hash128;
    /// Whether `Call` or `Drop` `i` of `body` has no effect a caller sees
    /// (`hd_mono::defaults::collapse_quiet`).
    fn quiet(&self, body: &Body, i: usize) -> bool;
    /// The arguments of the instance that runs generic local function
    /// `made[0]` (its sub-body) of `def`, instantiated from parameter index
    /// `made[1]` at `TyList(made[2])`, with sparse enclosing bindings
    /// `TyList(made[3])`, in `def`'s instance at `args`
    /// (`hd_mono::lifted_args`).
    fn lifted_args(&self, def: DefId, args: TyList, made: [u32; 4]) -> Option<TyList>;
    /// The generic local function `def`'s instance at `at` runs
    /// (`hd_tir::ir::lift`), at its types, as a body of its own whose first
    /// locals are its captures (`hd_tir::inline::function_body`), and the
    /// checked body's hash; `None` for any other instance.
    fn lifted_body(&self, def: DefId, at: TyList) -> Option<(Body, Hash128)>;
    /// The instance body of `def` at `args` when a call of it always
    /// returns the same read-only reference to data it built once, a
    /// body of kind `Handle` (`annot.handle.constants`), with its hash;
    /// `None` for any other item (`crate::static_data`).
    fn once_body(&self, def: DefId, args: TyList) -> Option<(std::sync::Arc<Body>, Hash128)> {
        let _ = (def, args);
        None
    }
    /// The init body of the module of top-level binding `def`, at its
    /// instance, with its hash and the value its one store gives
    /// ([`crate::static_data::stored_globals`]), when only that store
    /// writes the binding and nothing changes it in place, a `:=` binding
    /// (`expr.bind.one-name`); `None` for any other (`crate::static_data`).
    fn constant_global(&self, def: DefId) -> Option<crate::static_data::Constant> {
        let _ = def;
        None
    }
    /// The code of the closure of own type `closure`, a non-generic
    /// item's literal, as a body of its own whose first locals are its
    /// captures (`hd_tir::inline::function_body`), a hash of it, and
    /// whether each capture shares its variable through a cell
    /// (`CaptureMode::shares`); `None` for any other closure (#2910).
    fn closure_body(&self, closure: Ty) -> Option<(Body, Hash128, Vec<bool>)> {
        let _ = closure;
        None
    }
    /// Whether the closure of own type `closure` shares a captured
    /// variable through a cell (`CaptureMode::shares`).
    fn closure_shares(&self, closure: Ty) -> bool {
        let _ = closure;
        false
    }
    /// Scalar replacement (`crate::sroa`) of one site's copy, where the
    /// pipeline runs it, before its tag tests fold, so the site's
    /// arguments reach what the copy reads through its own `&mut self`
    /// bindings ([`crate::known_variant::run_given`]).
    fn clean_copy(&self, copy: &mut Body) {
        let _ = copy;
    }
    /// Thread known constructor predecessors after this site's constants and
    /// variants have folded, before pricing the same body that will splice.
    /// A refused rewrite keeps the original call.
    fn thread_copy(&self, _copy: &mut Body) -> Option<()> {
        Some(())
    }
    /// The cleanup an instance's own body takes after the inliner, given
    /// to a callee's copy once its own calls are copied (`inlined` when
    /// any was), with its hash: a caller prices and copies the callee as
    /// its instance simplifies (#3034). Returns the copy's hash; `None`
    /// where a pass refuses the copy, whose call then stays.
    fn simplify(&self, copy: &mut Body, inlined: bool, hash: Hash128) -> Option<Hash128>;

    /// None includes exports, table uses and recursive calls.
    fn sole_caller(&self, def: DefId) -> Option<DefId>;

    // The generator facts structure specialization reads
    // (`crate::structure_specialize`), so `hd_opt` stays independent of
    // `hd_structure`.
    /// An inherent operation on the standard member directory or its list.
    fn directory_method(&self, def: DefId, name: &str, receiver: Ty) -> bool;
    /// The Index trait method.
    fn index_method(&self) -> DefId;
    /// Whether a constructed variant needs no cleanup.
    fn inert_variant(&self, body: &Body, i: usize) -> bool;
    /// The private template selected by collection for a closed receiver.
    fn private_template(&self, callee: &Callee) -> Option<(DefId, TyList)>;
    /// The selected Source operation.
    fn source_method(&self, method: DefId, name: &str) -> bool;
    /// `Iterable.into_iter` and `Iterator.next`.
    fn list_iteration(&self) -> (DefId, DefId);
    /// The dense supplied traversal with its proven source cursor.
    fn counted_build(
        &self,
        method: DefId,
        args: TyList,
        cursor: u32,
        sequential: bool,
        subject: Option<u32>,
    ) -> Option<Body>;
    /// A compiler-supplied traversal, with the same generated family used
    /// by collection. User Structure implementations do not satisfy this.
    fn supplied_traversal(
        &self,
        origin: DefId,
        callee: &Callee,
    ) -> Option<(Body, Hash128, TyList, Traversal)>;

    /// Whether `def` is the hidden `walk` body emitted by `hd_structure`.
    fn generated_structure_walk(&self, def: DefId) -> bool;

    /// Whether `def` is the hidden `build` body emitted by `hd_structure`.
    fn generated_structure_build(&self, def: DefId) -> bool;

    /// Whether `def` is the hidden `describe` body emitted by `hd_structure`.
    fn generated_structure_describe(&self, def: DefId) -> bool;

    /// The compiler-known `std.meta.Describer` trait.
    fn describer_trait(&self) -> DefId;

    /// The compiler-known `std.meta.Walker` trait.
    fn walker_trait(&self) -> DefId;

    /// The compiler-known `std.meta.Source` trait.
    fn source_trait(&self) -> DefId;

    /// The data-only `Walker` hooks whose defaults bridge to the ordinary
    /// protocol.
    fn walker_data_variant(&self) -> DefId;
    fn walker_data_member(&self) -> DefId;

    /// A generated immutable handle factory, if `def` is one.
    fn generated_structure_handle(&self, def: DefId) -> Option<GeneratedHandle>;

    /// For a generated handle factory `def` at `args`: whether building its record
    /// runs only discardable calls, with a digest of
    /// the body that says so. A member's or variant's facts body runs
    /// user code (`annot.fact.read`), so a handle with one is not inert.
    fn inert_handle(&self, def: DefId, args: TyList) -> Option<(bool, Hash128)>;

    // Declaration facts (`crate::fact_specialize`).
    fn reads_fact(&self, def: DefId) -> bool;
    fn list_is_empty(&self, def: DefId) -> bool;

    // The backend's type layout, as the mutation scan reads it
    // (`crate::whole`).
    /// `t` with newtypes erased: what its layout reads.
    fn strip(&self, t: Ty) -> Ty;
    /// The stripped target of a mutable reference type of either kind, or
    /// none.
    fn mutable_counted_ref_target(&self, t: Ty) -> Option<Ty>;
}

/// What preparing one copy read ([`OptEnv::reads_close`]).
pub type CopyReads = Option<std::sync::Arc<[u8]>>;

/// The items of a cycle of calls the inliner found ([`Memo`]).
type Cycle = std::sync::Arc<[DefId]>;

/// A release build's inliner state for one run. Only looked up, never
/// iterated, so output stays deterministic. Each answer keeps what making
/// it read, which a caller that takes the answer reads too
/// ([`OptEnv::reads_note`]).
#[derive(Default)]
pub struct Memo {
    pub uses: std::sync::OnceLock<HashMap<usize, ModuleUses>>,
    initializers: initializers::Cache,
    /// Per callee and type arguments, the copy a call of it inlines, its
    /// own calls copied first, and its hash, or `None` when a call of it
    /// stays (`callee_copy`).
    inlined: Mutex<HashMap<(DefId, TyList), Option<readers::Candidate>>>,
    /// The instances the inliner found on a cycle of calls
    /// (`inline_into`): a call of one stays a call.
    recursive: Mutex<HashSet<(DefId, TyList)>>,
    /// Per flag method instance (`annot.bound.recursive.flag`), its
    /// solved value and the constant its call copies as, or `None` where
    /// the call stays a call (`flag_site`). Insert-once: the first value
    /// written stays; a thread that solved the same component meanwhile
    /// found the same values, and drops them.
    flags: Mutex<HashMap<(DefId, TyList), Solved>>,
    /// Per `inlined` entry and solved flag, what making it read.
    reads: Mutex<HashMap<(DefId, TyList), CopyReads>>,
    /// Per `recursive` entry, the items of the cycle it was found on,
    /// whose bodies keep it one.
    cycles: Mutex<HashMap<(DefId, TyList), Cycle>>,
    /// Per item, type arguments and whether its call is awaited, the
    /// item a forwarder calls ([`Step`]).
    forwards: Mutex<HashMap<(DefId, TyList, bool), Step>>,
}

/// One item's answer in [`Memo::forwards`]: the item it forwards to, or
/// `None` where it is no forwarder or is on a chain that comes back to
/// itself; and whether finding that read its checked body, which each
/// caller that takes the answer reads too.
#[derive(Clone, Copy, Debug)]
struct Step {
    link: Option<Link>,
    read: bool,
}

/// A forwarder's one call ([`hd_tir::inline::forwarder`]): its row, the
/// forwarder's checked body hash, and the item and type arguments it calls.
#[derive(Clone, Copy, Debug)]
struct Link {
    row: u32,
    hash: Hash128,
    next: (DefId, TyList),
}

/// Where a call through a chain of forwarders goes: the item at the
/// chain's end, and each forwarder with its call row and checked body
/// hash, in call order.
struct Forward {
    target: (DefId, TyList),
    through: Vec<(DefId, u32, Hash128)>,
}

impl Memo {
    /// Notes in `env`'s innermost frame what the answers this memo gives
    /// for `key` read: its copy's or solve's reads, and its cycle's
    /// bodies. One that has none yet (another thread's copy, whose frame
    /// has not closed) cannot be stored.
    fn note(&self, env: &dyn OptEnv, key: (DefId, TyList)) {
        if let Some(cycle) = lock(&self.cycles).get(&key).cloned() {
            env.reads_bodies(&cycle);
        }
        if lock(&self.inlined).contains_key(&key) || lock(&self.flags).contains_key(&key) {
            env.reads_note(&lock(&self.reads).get(&key).cloned().flatten());
        }
    }

    /// Marks each of `keys` recursive, found on a cycle through the items
    /// `cycle`.
    fn mark(&self, keys: impl IntoIterator<Item = (DefId, TyList)>, cycle: &Cycle) {
        let mut recursive = lock(&self.recursive);
        let mut cycles = lock(&self.cycles);
        for key in keys {
            recursive.insert(key);
            cycles.entry(key).or_insert_with(|| cycle.clone());
        }
    }

    /// A completed preparation wins; otherwise a cycle published by another
    /// worker keeps the call before that worker finishes its preparation.
    /// `Continue` means neither worker has settled this instance yet.
    fn cached_copy(&self, key: (DefId, TyList)) -> ControlFlow<Option<Inlined>> {
        let made = lock(&self.inlined).get(&key).cloned();
        match made {
            Some(made) => ControlFlow::Break(made.and_then(readers::Candidate::ordinary)),
            None if lock(&self.recursive).contains(&key) => ControlFlow::Break(None),
            None => ControlFlow::Continue(()),
        }
    }
}

/// A flag's solved value and its copy ([`Memo`]), both `None` where the
/// call stays a call.
type Solved = (Option<bool>, Option<Inlined>);

/// What a call of a flag method copies (`flag_site`).
enum FlagSite {
    /// Its solved value.
    Folded(Box<Inlined>),
    /// Nothing: the call stays a call, a node of the solve in progress.
    Kept,
    /// Whatever the ordinary rules copy: not a flag, or one the solve
    /// leaves to its runtime flag.
    Plain,
}

/// A copy on the inliner's stack: its function and type arguments, or no
/// type arguments for the body being inlined into, whose instance the
/// inliner is not told. A frame with none stands for every instance of
/// its function.
type Frame = (DefId, Option<TyList>);

/// A callee, as rustc's `Instance`: item `def` at `args`, or, `lifted`,
/// the generic local function item `def`'s instance at `args` runs
/// (`hd_tir::ir::lift`), or, `closure`, the code of the closure literal
/// of item `def` whose own type is `args`' one type (#2910). Neither of
/// the last two declares a hint or result of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    def: DefId,
    args: TyList,
    lifted: bool,
    closure: bool,
}

impl Key {
    fn new(def: DefId, args: TyList, lifted: bool, closure: bool) -> Self {
        Self {
            def,
            args,
            lifted,
            closure,
        }
    }

    /// Whether the callee is a local function's or a closure's, with no
    /// declaration of its own.
    fn local(self) -> bool {
        self.lifted || self.closure
    }
}

/// A `CallValue` of a closure whose own type is known (#2910): the
/// closure's type, its item, and its captures' types.
#[derive(Clone)]
struct KnownClosure {
    ty: Ty,
    item: DefId,
    captures: Vec<Ty>,
}

/// Whether the closure value `CallValue` `c` calls is read from this
/// body's own frame: a place of a local with no dereference, or one
/// dereference of a local reference whose one store is a `Ref` of such
/// a place (a copied `&mut self` method's receiver, bound to the
/// caller's local). A copy of a closure that shares a capture reads the
/// cell's address out of that value and keeps the loan while it uses the
/// cell; behind any other reference, a call inside the copy could write
/// the closure's place through another reference to it, which the
/// closure's own call, one instruction, never spans
/// (`ref.excl.alias.conflict`). One scan of the stores per link, at most
/// one link per local.
fn in_frame(body: &Body, c: usize) -> bool {
    let Some(read) = Ref(body.data[c][0]).as_inst().map(|v| v.0 as usize) else {
        return false;
    };
    if body.tags[read] != Tag::Read {
        return false;
    }
    let mut word = body.data[read][0];
    for _ in 0..body.local_ty.len() {
        let p = body.view(word);
        let Some(l) = p.local() else {
            return false;
        };
        let mut steps = p.steps(body);
        match steps.next() {
            Some(Proj::Deref) => {}
            _ => return p.steps(body).all(|s| s != Proj::Deref),
        }
        if steps.any(|s| s == Proj::Deref) || body.local_flags[l as usize] & local_flags::PARAM != 0
        {
            return false;
        }
        // The reference's one store, of a `Ref`, and no `Ref` of it: the
        // writes through it are the referent's.
        let mut stores = (0..body.len()).filter(|&i| {
            matches!(body.tags[i], Tag::Store | Tag::Ref) && {
                let q = body.view(body.data[i][0]);
                q.local() == Some(l) && q.steps(body).all(|s| s != Proj::Deref)
            }
        });
        let (Some(s), None) = (stores.next(), stores.next()) else {
            return false;
        };
        let Some(r) = Ref(body.data[s][1]).as_inst().map(|v| v.0 as usize) else {
            return false;
        };
        if body.tags[s] != Tag::Store
            || !body.view(body.data[s][0]).whole()
            || body.tags[r] != Tag::Ref
        {
            return false;
        }
        word = body.data[r][0];
    }
    false
}

/// A copy a call inlines, and its hash ([`Memo`]).
type Inlined = (Body, Hash128);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Non-generic bodies skip instantiation. Resolve bound calls at closed
/// receivers (including opaque results) before inlining both ordinary
/// bodies and analysis copies of initializers. Open receivers stay bound.
pub fn rechoose_closed(env: &dyn OptEnv, body: &mut Body) {
    hd_tir::inline::rechoose(body, &|t, s, a| {
        let s = hd_mono::reveal(env.pool(), env, s)?;
        env.select_choice(t, s, a)
    });
}

/// Copies into `body` each call of a small function `callee_copy`
/// allows (`docs/compiler/tir-v2.md`, "The inliner"), before the passes,
/// each parameter bound by its pass mode, and returns the body's hash with
/// each copied callee's TIR hash.
pub fn inline_calls(env: &dyn OptEnv, body: &mut Body, args: TyList, hash: Hash128) -> Hash128 {
    let copy = |env: &dyn OptEnv, body: &mut Body| {
        let h = inline_raw(env, body, args, hash);
        initializers::fold(env, body, h)
    };
    let name = if env.memo().is_some() {
        "inline_calls"
    } else {
        "inline_calls_dev"
    };
    recorded(env, name, body, (args, hash), copy)
}

#[cfg(feature = "test-utils")]
mod tape;

/// Runs `pass` over `body`, recorded under `name` with all it asks of the
/// environment when recording is on (`tape`). `given` are its arguments
/// besides the body.
pub(crate) fn recorded<A: Put, R: Put + PartialEq>(
    env: &dyn OptEnv,
    name: &'static str,
    body: &mut Body,
    given: A,
    pass: impl Fn(&dyn OptEnv, &mut Body) -> R,
) -> R {
    #[cfg(feature = "test-utils")]
    let out = tape::run(env, name, body, given, pass);
    #[cfg(not(feature = "test-utils"))]
    let out = {
        let _ = (name, given);
        pass(env, body)
    };
    out
}

/// [`hd_mono::defaults::collapse`], recorded.
fn collapse(env: &dyn OptEnv, body: &Body) -> Option<Body> {
    let target = env.pool().target();
    remade(
        || env.names(),
        "collapse",
        body,
        |body, _| hd_mono::defaults::collapse(body, target),
    )
}

mod initializers;
mod readers;
pub use initializers::fold as fold_initializers;

// Initializer discovery uses this entry point. It must never start a
// second initializer walk on the native stack.
fn inline_raw(env: &dyn OptEnv, body: &mut Body, args: TyList, hash: Hash128) -> Hash128 {
    let stack = Stack::new((body.item, None), false, env.inline_hint(body.item));
    stack.root_args.set(args);
    run_inline(env, body, hash, &stack)
}

/// The inliner's stack of copies ([`Frame`]), the caller first, and
/// whether they are copied for a flag solve (`solve_flags_from`), passed
/// down explicitly as rustc's query stack is: inside a solve, every flag
/// call not yet solved is one of the solve's members (its scan adds those
/// the copy keeps), so it stays a call (`FlagSite::Kept`).
struct Stack {
    frames: RefCell<Vec<Frame>>,
    by_def: RefCell<HashMap<DefId, Vec<usize>>>,
    by_key: RefCell<HashMap<Frame, Vec<usize>>>,
    pending: RefCell<Option<CopyRequest>>,
    work: Cell<InlineWork>,
    marks: RefCell<CycleMarks>,
    solving: bool,
    /// The root body's type arguments, when its frame has none.
    root_args: Cell<TyList>,
}

/// Every cycle selects a suffix. Sorted stacks need only inspect/pop their
/// tails: each active frame is marked at most once, including repeated back
/// edges. Non-Always membership must survive marking to retain the policy.
#[derive(Default)]
struct CycleMarks {
    non_always: Vec<usize>,
    pending_non_always: Vec<usize>,
    pending_all: Vec<usize>,
}

type Reply = Rc<RefCell<Option<Option<Inlined>>>>;
struct CopyRequest {
    key: Key,
    reply: Reply,
}

/// A callee request suspends only this frame. It never polls its child:
/// the trampoline owns that child's future in a separate heap work frame.
struct CopyWait<'a> {
    stack: &'a Stack,
    key: Key,
    reply: Reply,
}
impl Future for CopyWait<'_> {
    type Output = Option<Inlined>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(made) = self.reply.borrow_mut().take() {
            return Poll::Ready(made);
        }
        *self.stack.pending.borrow_mut() = Some(CopyRequest {
            key: self.key,
            reply: self.reply.clone(),
        });
        Poll::Pending
    }
}

type CopyTask<'a> = (Pin<Box<dyn Future<Output = Option<Inlined>> + 'a>>, Reply);

/// Poll only the deepest unfinished callee. Native poll depth is constant;
/// suspended rounds retain their cursor, sites and borrowed effect indexes.
/// Flag solving may enter one separate trampoline; solving mode prevents
/// another flag solve, so that nesting is bounded by two, not call depth.
fn run_inline(env: &dyn OptEnv, body: &mut Body, hash: Hash128, stack: &Stack) -> Hash128 {
    let mut root = std::pin::pin!(env.inline_into(body, hash, stack));
    let mut work: Vec<(CopyTask<'_>, Key)> = Vec::new();
    let memo = env.memo();
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        let mut counts = stack.work.get();
        counts.polls += 1;
        stack.work.set(counts);
        if let Some(((task, reply), _)) = work.last_mut() {
            if let Poll::Ready(made) = task.as_mut().poll(&mut cx) {
                *reply.borrow_mut() = Some(made);
                if let (Some(memo), Some((_, key))) = (memo, work.pop()) {
                    let reads = env.reads_close();
                    let key = (key.def, key.args);
                    lock(&memo.reads).entry(key).or_insert(reads);
                }
                continue;
            }
        } else if let Poll::Ready(hash) = root.as_mut().poll(&mut cx) {
            env.inline_work(stack.work.get());
            return hash;
        }
        let pending = stack.pending.borrow_mut().take();
        // ruled out: these private futures await only CopyWait; every Pending
        // poll posts exactly one request and only its child can resume it.
        assert!(
            pending.is_some(),
            "inliner suspended without a callee request"
        );
        if let Some(CopyRequest { key, reply }) = pending {
            if memo.is_some() {
                env.reads_open();
            }
            work.push(((Box::pin(env.prepare_callee(key, stack)), reply), key));
            let mut counts = stack.work.get();
            counts.preparations += 1;
            counts.depth = counts.depth.max(work.len());
            stack.work.set(counts);
        }
    }
}

impl Stack {
    fn new(first: Frame, solving: bool, hint: InlineHint) -> Self {
        let stack = Self {
            frames: RefCell::new(Vec::new()),
            by_def: RefCell::new(HashMap::default()),
            by_key: RefCell::new(HashMap::default()),
            pending: RefCell::new(None),
            work: Cell::new(InlineWork::default()),
            marks: RefCell::new(CycleMarks::default()),
            solving,
            root_args: Cell::new(TyList::EMPTY),
        };
        stack.push(first, hint);
        stack
    }
    fn push(&self, frame: Frame, hint: InlineHint) {
        let at = self.frames.borrow().len();
        self.by_def
            .borrow_mut()
            .entry(frame.0)
            .or_default()
            .push(at);
        self.by_key.borrow_mut().entry(frame).or_default().push(at);
        self.frames.borrow_mut().push(frame);
        let mut marks = self.marks.borrow_mut();
        marks.pending_all.push(at);
        if hint != InlineHint::Always {
            marks.non_always.push(at);
            marks.pending_non_always.push(at);
        }
    }
    fn pop(&self) {
        let mut frames = self.frames.borrow_mut();
        if let Some(frame) = frames.pop() {
            let at = frames.len();
            let mut marks = self.marks.borrow_mut();
            let CycleMarks {
                non_always,
                pending_non_always,
                pending_all,
            } = &mut *marks;
            for indices in [non_always, pending_non_always, pending_all] {
                if indices.last() == Some(&at) {
                    indices.pop();
                }
            }
            if let Some(indices) = self.by_def.borrow_mut().get_mut(&frame.0) {
                indices.pop();
            }
            if let Some(indices) = self.by_key.borrow_mut().get_mut(&frame) {
                indices.pop();
            }
        }
    }
    /// The type arguments of the body the top frame copies into.
    fn args(&self) -> TyList {
        let top = self.frames.borrow().last().and_then(|f| f.1);
        top.unwrap_or(self.root_args.get())
    }
    /// First matching concrete/wildcard ancestor; hash lookups do not walk depth.
    fn exact(&self, def: DefId, args: TyList) -> Option<usize> {
        let mut counts = self.work.get();
        counts.ancestor_queries += 1;
        self.work.set(counts);
        let keys = self.by_key.borrow();
        [(def, None), (def, Some(args))]
            .into_iter()
            .filter_map(|key| keys.get(&key).and_then(|v| v.first()).copied())
            .min()
    }
    /// The first active copy of `(def, args)`, or past the depth bound.
    /// For a lifted function's or a closure's (`local`, [`Key::local`]),
    /// keyed by its item `def`, the root's frame, which names `def` at
    /// any arguments, is one only at the root's own: a closure's code
    /// copied into a callee of its item is no call of the item.
    fn cycle(&self, def: DefId, args: TyList, local: bool) -> Option<usize> {
        let keys = self.by_key.borrow();
        let first = |key: Frame| keys.get(&key).and_then(|v| v.first()).copied();
        let root = || (self.root_args.get() == args).then(|| first((def, None)))?;
        let active = if local {
            first((def, Some(args))).or_else(root)
        } else {
            self.exact(def, args)
        };
        active.or_else(|| {
            let defs = self.by_def.borrow();
            let indices = defs.get(&def)?;
            (indices.len() >= usize::from(hd_mono::layout::MAX_DEPTH))
                .then(|| indices.first().copied())
                .flatten()
        })
    }
    fn mark_cycle(&self, at: usize, mut mark: impl FnMut(Frame)) {
        let mut marks = self.marks.borrow_mut();
        let pending = if marks.non_always.last().is_some_and(|&i| i >= at) {
            &mut marks.pending_non_always
        } else {
            &mut marks.pending_all
        };
        let frames = self.frames.borrow();
        while pending.last().is_some_and(|&i| i >= at) {
            if let Some(i) = pending.pop() {
                mark(frames[i]);
            }
        }
    }
    #[cfg(test)]
    fn members(&self, at: usize) -> Vec<Frame> {
        self.frames.borrow()[at..].to_vec()
    }
}

impl dyn OptEnv + '_ {
    /// The backend's cost of each row with each call's penalty
    /// ([`Priced`]), which prices a copy.
    fn rows(&self) -> Priced<'_> {
        Priced(self)
    }

    /// [`hd_tir::inline::inline_local_closures`] of `body`, recorded.
    fn local_closures(
        &self,
        body: &mut Body,
        fits: &dyn Fn(&Body, usize, &mut Body) -> bool,
    ) -> Result<bool, String> {
        pass(
            || self.names(),
            "inline_local_closures",
            body,
            |body, rec| {
                rec.in_order();
                rec.given("limit", INLINE_THRESHOLD);
                let fits = |caller: &Body, call: usize, copy: &mut Body| {
                    if !rec.on() {
                        return fits(caller, call, copy);
                    }
                    let before = copy.clone();
                    let (yes, _) = rec.ask("fits", (call, &before), || {
                        let yes = fits(caller, call, copy);
                        (yes, copy.clone())
                    });
                    yes
                };
                let rows = self.rows();
                let cost = hd_tir::inline::AskedCost(&rows, rec);
                hd_tir::inline::inline_local_closures(body, INLINE_THRESHOLD, &cost, &fits)
            },
        )
    }

    /// [`flag_fields::lengths`] of `body`, recorded.
    fn flag_lengths(&self, body: &mut Body) {
        recorded(self, "flag_lengths", body, (), |env, body| {
            flag_fields::lengths(env, body);
        });
    }

    /// [`inline_calls`] inside the copies on `stack`, the caller first: a
    /// call of one of them stays a call, so recursion never inlines.
    async fn inline_into(&self, body: &mut Body, hash: Hash128, stack: &Stack) -> Hash128 {
        let mut hash = hash;
        // A call through a function reference the body knows is a call
        // of its item, which may copy in turn. A copy may bring more: a
        // default's enclosing call turns plain, and a copy taken as written
        // (`callee_copy`) keeps calls of its own. Those in a loop are judged
        // as the caller's in the next round. Outside a loop one saves little,
        // and a larger function may lose V8's own inlining of it
        // (binary_trees' allocator, 290 to 317 ms).
        let release = self.memo().is_some();
        if release {
            self.direct_item_calls(body);
            hash = self.call_forwarded(body, hash, None).0;
        }
        let mut loops_only = false;
        // The rows a round judges: every row first, then only the calls
        // the last round's copies added and those changed in place since,
        // as LLVM's `InlinerPass::run` queues an inlined body's call sites
        // and does not scan its caller again. A change that may expose a
        // call elsewhere (a fold of built-once data, a closure literal's
        // copy, a default's enclosing call, a writer's reader), or a round
        // after one that judged only loop sites, judges every row again.
        let mut visit: Option<Vec<u32>> = None;
        for _ in 0..MAX_ROUNDS {
            // Reads of built-once data, and calls through its closures
            // (`crate::static_data`), before the literals and calls they
            // expose are judged.
            let used = if release {
                self.fold_static(body)
            } else {
                Vec::new()
            };
            let statics = !used.is_empty();
            if statics {
                let mut k = StableHasher::new("static-data");
                k.hash(hash);
                for h in used {
                    k.hash(h);
                }
                hash = k.finish();
                self.direct_item_calls(body);
            }
            let literals = release
                && self
                    .local_closures(body, &|caller, call, copy| {
                        let params = hd_tir::own::params(copy);
                        // A parameter of an open type, in a generic item's
                        // own body, has no layout yet: as an item call's
                        // (`Self::reference_params`), its instances inline it.
                        if params
                            .iter()
                            .any(|&local| self.is_open(copy.local_ty[local as usize]))
                        {
                            return false;
                        }
                        let references: Vec<_> = params
                            .iter()
                            .enumerate()
                            .filter_map(|(k, &local)| {
                                self.reference(copy.local_ty[local as usize])
                                    .then_some((k, copy.local_ty[local as usize]))
                            })
                            .collect();
                        if !references.is_empty()
                            && !self.read_only_reference_inputs(
                                &references,
                                copy,
                                self.site_lends(caller, call),
                            )
                        {
                            return false;
                        }
                        self.fits_call(caller, call, copy)
                    })
                    .unwrap_or(false);
            let defaults = body.tags.contains(&Tag::DefaultCall);
            if statics || literals {
                visit = None;
                hash = self.call_forwarded(body, hash, None).0;
            }
            let (h, copied, writer, mut fresh) = self
                .inline_round(body, hash, stack, loops_only, visit.as_deref())
                .await;
            let copied = copied || literals || statics;
            if copied {
                let pool = self.pool();
                // An item's or literal's copy opens its opaque result types,
                // as an instance does; the caller's still name the
                // calls' opaque results. The caller opens its own too, so a
                // value crossing between the two (an argument a parameter's
                // `Store` binds, a result the root's `Break` carries, a value
                // the caller stores) has one type on both sides. One that does
                // not open stays as it is: no copy names it (`fits_call`).
                // A bound's call at a receiver that opened is chosen
                // again, as an instance's is (`hd_mono::instantiate`).
                // This is the caller after copies, not a new callee
                // instance. Reveal in place through the builder's memo,
                // then rechoose only the calls whose receiver opened.
                hd_mono::substitute_body(pool, body, &mut |t| {
                    hd_mono::reveal(pool, self, t).unwrap_or(t)
                });
                let chosen = hd_tir::inline::rechoose(body, &|t, s, a| self.select_choice(t, s, a));
                if let Some(fresh) = &mut fresh {
                    fresh.extend(chosen);
                }
            }
            hash = h;
            if !(copied && release) {
                break;
            }
            let direct = self.direct_item_calls(body);
            // Only the calls this round's copies added or made direct can
            // be new forwarders' calls.
            if let Some(fresh) = &mut fresh {
                fresh.extend_from_slice(&direct);
                fresh.sort_stable();
                fresh.dedup();
            }
            let (h, forwarded) = self.call_forwarded(body, hash, fresh.as_deref());
            hash = h;
            let changed = !direct.is_empty() || !forwarded.is_empty();
            // A default exposes its enclosing call; a scalar writer or
            // a copied initializer can expose fields for another call. All
            // use the existing four-round budget. A round that judged only
            // loop sites left the others for a round that judges every site.
            let skipped = loops_only;
            loops_only = !(defaults || changed || writer || literals || statics);
            let again = defaults || writer || (skipped && !loops_only);
            visit = fresh.filter(|_| !again).map(|mut rows| {
                rows.extend(forwarded);
                rows.sort_stable();
                rows.dedup();
                rows
            });
        }
        hash
    }

    /// Whether `CallValue` `i` spreads its callee's inputs
    /// (`expr.call.spread.inputs`): its one argument has the type of the
    /// inputs tuple of the callee's function type, which is not the type
    /// of a one parameter that takes it whole.
    fn spreads_inputs(&self, body: &Body, i: usize) -> bool {
        let pool = self.pool();
        let args = body.call_args(i);
        let (Some(callee), [arg]) = (body.value_ty(body.data[i][0]), args) else {
            return false;
        };
        let TyData::Fn { params, inputs, .. } = pool.get(pool.fn_view(callee)) else {
            return false;
        };
        let tuple = pool.types().inputs_tuple(params, inputs);
        body.value_ty(*arg) == Some(tuple) && pool.list_items(params) != [tuple]
    }

    /// Makes each plain call of a forwarder in `body` call the item its
    /// chain of forwarders ends at ([`hd_tir::inline::call_through`]). LLVM's
    /// bottom-up inliner finds a forwarder already collapsed to its callee,
    /// so a caller copies the chain's end once. Here a forwarder's copy keeps
    /// its parameter bindings and blocks, and a chain of them would be
    /// copied, and scanned, once for each link. The chain's checked bodies
    /// are this body's reads, and their hashes join `hash`.
    fn call_forwarded(
        &self,
        body: &mut Body,
        hash: Hash128,
        among: Option<&[u32]>,
    ) -> (Hash128, Vec<u32>) {
        let mut rows = Vec::new();
        if self.memo().is_none() {
            return (hash, rows);
        }
        let every: Option<Vec<u32>> = among
            .is_none()
            .then(|| (0..hd_tir::ir::u32_of(body.len())).collect());
        let among: &[u32] = among.or(every.as_deref()).unwrap_or_default();
        let mut k = None;
        for c in among.iter().map(|&c| c as usize) {
            let awaited = match body.tags[c] {
                Tag::Call => false,
                Tag::Await => true,
                _ => continue,
            };
            let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(body, c) else {
                continue;
            };
            // Whether each item forwards is read from its checked body
            // ([`Self::forward`]), as a copy of it would be.
            let Some(forward) = self.forward(def, targs, awaited) else {
                continue;
            };
            let k = k.get_or_insert_with(|| {
                let mut k = StableHasher::new("forwarded");
                k.hash(hash);
                k
            });
            let mut through = Vec::with_capacity(forward.through.len());
            for &(d, row, h) in &forward.through {
                k.hash(h);
                through.push((d, row));
            }
            let (def, targs) = forward.target;
            hd_tir::inline::call_through(body, c, &through, &Callee::Item { def, targs });
            rows.push(hd_tir::ir::u32_of(c));
        }
        (k.map_or(hash, |k| k.finish()), rows)
    }

    /// Where a call of `def` at `targs` goes when `def` is a forwarder
    /// ([`hd_tir::inline::forwarder`]), followed to the first item that is
    /// none; `None` when `def` is none, or its chain comes back to an item
    /// already on it. Each item's link is found once ([`Memo::forwards`]);
    /// a call's chain is read from them, as long as the frames it records.
    /// The checked bodies the answer read are this call's reads.
    fn forward(&self, def: DefId, targs: TyList, awaited: bool) -> Option<Forward> {
        let memo = self.memo()?;
        let mut path: Vec<((DefId, TyList), Link)> = Vec::new();
        let mut read = Vec::new();
        let mut at = (def, targs);
        loop {
            // An item twice on the chain, at any type arguments, is a
            // cycle, or a recursion whose types grow: no call ends it.
            if path.iter().any(|(p, _)| p.0 == at.0) {
                let mut forwards = lock(&memo.forwards);
                for &(p, _) in &path {
                    forwards.insert(
                        (p.0, p.1, awaited),
                        Step {
                            link: None,
                            read: true,
                        },
                    );
                }
                drop(forwards);
                self.reads_bodies(&read);
                return None;
            }
            let known = lock(&memo.forwards).get(&(at.0, at.1, awaited)).copied();
            let step = known.unwrap_or_else(|| {
                let step = self.forward_step(at.0, at.1, awaited);
                lock(&memo.forwards).insert((at.0, at.1, awaited), step);
                step
            });
            if step.read {
                read.push(at.0);
            }
            let Some(link) = step.link else {
                break;
            };
            path.push((at, link));
            at = link.next;
        }
        self.reads_bodies(&read);
        (!path.is_empty()).then(|| Forward {
            target: at,
            through: path.iter().map(|&(p, l)| (p.0, l.row, l.hash)).collect(),
        })
    }

    /// One link of [`Self::forward`]: `def`'s one call, when `def` at
    /// `targs` is a forwarder whose call a caller may make itself: not
    /// `.Never`, with no requirement row, its call's result its declared
    /// one (an opaque result is not), and awaiting its call exactly when
    /// its own call is awaited. A trait method's call is no forwarder's
    /// ([`hd_tir::inline::forwarder`] takes an item's).
    fn forward_step(&self, def: DefId, targs: TyList, awaited: bool) -> Step {
        let none = |read| Step { link: None, read };
        if self.inline_hint(def) == InlineHint::Never || self.suspends(def) != awaited {
            return none(false);
        }
        let Some((_, _, requires)) = self.signature(def) else {
            return none(false);
        };
        let Some((body, h)) = self.checked_body(def) else {
            return none(false);
        };
        let Some((row, tag, next, next_args)) = hd_tir::inline::forwarder(body) else {
            return none(true);
        };
        if requires || (tag == Tag::Await) != awaited || self.result(def) != Some(body.ty[row]) {
            return none(true);
        }
        let pool = self.pool();
        let next_args = if targs == TyList::EMPTY || next_args == TyList::EMPTY {
            next_args
        } else {
            let items: Vec<_> = (pool.list_items(next_args).iter())
                .map(|&t| hd_mono::subst(pool, self, def, targs, t))
                .collect();
            pool.list(&items)
        };
        Step {
            link: Some(Link {
                row: hd_tir::ir::u32_of(row),
                hash: *h,
                next: (next, next_args),
            }),
            read: true,
        }
    }

    /// Rewrites each `CallValue` whose callee is a function reference to
    /// an item (`ItemRef`), directly or through a local stored once with
    /// one, into a `Call` of that item (#1385): the value's code is the
    /// item's adapter, which only calls it. Not for a trait method's
    /// reference, an item that suspends, or a call of another arity than
    /// the item's, one whose inputs tuple the adapter spreads. Preserves
    /// the call's checked provider packet: later copying cannot rediscover
    /// lexical suppliers. Returns the rows it rewrote.
    fn direct_item_calls(&self, body: &mut Body) -> Vec<u32> {
        let mut changed = Vec::new();
        if !body.tags.contains(&Tag::ItemRef) {
            return changed;
        }
        let sets = value_sets(body);
        for i in 0..body.len() {
            let Some(made) =
                known_value(body, &sets, i).filter(|&m| body.tags[m as usize] == Tag::ItemRef)
            else {
                continue;
            };
            let [a, w] = body.data[made as usize];
            let (Some(&d), Some(&targs)) = (body.record(a).first(), body.record(w).first()) else {
                continue;
            };
            let def = DefId::from_raw(d);
            let method_of_trait = self
                .parent(def)
                .is_some_and(|(owner, _)| self.impl_head(owner).is_none());
            // A spread of the callee's inputs (`expr.call.spread.inputs`)
            // stays a value call: its one argument is the whole inputs
            // tuple, which the adapter spreads into the parameters, where
            // a `Call` passes one value per parameter, which the ownership
            // passes read by position (#3116). The instance keeps the
            // spread as that argument's type: the inputs tuple of the
            // callee's function type, and not that of its one parameter.
            if method_of_trait
                || self.suspends(def)
                || self.spreads_inputs(body, i)
                || self.signature(def).is_none_or(|sig| sig.1)
            {
                continue;
            }
            // CallValue and Call use the same argument/footer record.
            // Keep the checker's provider evidence, not a second trailer.
            let args = body.data[i][1];
            let callee = body.push_record(&[0, d, targs]);
            body.tags[i] = Tag::Call;
            body.data[i] = [callee, args];
            changed.push(hd_tir::ir::u32_of(i));
        }
        changed
    }

    /// One round of [`Self::inline_into`] over the rows `visit` names,
    /// ascending, or every row: the body's hash with each copied callee's,
    /// whether it copied any, whether a copy can expose new slot facts, and the
    /// rows the copies added, ascending (`None` when a removal renumbered
    /// the body after them).
    async fn inline_round(
        &self,
        body: &mut Body,
        hash: Hash128,
        stack: &Stack,
        loops_only: bool,
        visit: Option<&[u32]>,
    ) -> (Hash128, bool, bool, Option<Vec<u32>>) {
        let mut k = StableHasher::new("inline");
        k.hash(hash);
        let (mut sites, mut hashes) = (Vec::new(), Vec::new());
        // The caller's analyses, each built on first use in this round, as
        // LLVM's analysis manager does: a body with no known call builds
        // none, and the copy-in reuses this round's topology.
        let topo = OnceCell::new();
        // The rows of the caller's cold arms, for its cold sites.
        let cold = OnceCell::new();
        // An initializer without a signature needs a scan for awaits.
        let suspending = OnceCell::new();
        // Whether `body` may be copied into its callers whole.
        let release = self.memo().is_some();
        let (origins, uses) = (OnceCell::new(), OnceCell::new());
        let writer_origins = || {
            let made = origins.get_or_init(|| release.then(|| writer_origins(body)));
            made.as_deref().unwrap_or_default()
        };
        let writer_uses = || {
            let made = uses.get_or_init(|| release.then(|| writer_uses(body)));
            made.as_deref().unwrap_or_default()
        };
        let mut caller_effects = None;
        // The caller's run-time loan sites, for arguments named in place.
        let loan_sites = OnceCell::new();
        // Built-once data the caller reads, for forwarders' loans.
        let loan_statics = OnceCell::new();
        // The variants the caller's arguments give, for derived sites.
        let arguments = OnceCell::new();
        // What each local lent once holds at its lend, for the site facts.
        let lends = OnceCell::new();
        // Calls are visited backwards. A failed site may depend on an
        // initializer we have yet to copy in this batch.
        let mut pending = HashSet::default();
        let once = |def, args| self.once_body(def, args);
        let globals = |def| self.constant_global(def);
        let sets =
            (self.memo().is_some() && body.tags.contains(&Tag::Closure)).then(|| value_sets(body));
        let args = stack.args();
        let mut lifted_sites = false;
        let every: Option<Vec<u32>> = visit
            .is_none()
            .then(|| (0..hd_tir::ir::u32_of(body.len())).collect());
        let rows: &[u32] = visit.or(every.as_deref()).unwrap_or_default();
        for c in rows
            .iter()
            .rev()
            .map(|&c| c as usize)
            .filter(|&c| c < body.len())
        {
            let mut counts = stack.work.get();
            counts.rows += 1;
            stack.work.set(counts);
            // A local function's default call lends earlier arguments its
            // closure views (`Body::call_lends`); a copy would bind them
            // by a `Store`, which takes them. It stays a call.
            if body.call_lends(c) != 0 {
                continue;
            }
            let lifted = (sets.as_ref()).and_then(|sets| self.lifted_call(body, sets, c, args));
            let in_loop =
                topo.get_or_init(|| hd_tir::ir::Topology::new(body)).loop_of[c] != hd_tir::ir::NONE;
            // A known closure's call is a direct call of its code, which
            // this body's instance fixes: it is priced and copied here, as
            // LLVM's bottom-up inliner copies a callee's direct calls
            // before the callee's callers ask for it. Leaving it for a
            // caller to take along leaves it a call wherever no caller
            // copies this body (a `dyn` method's).
            let closure = (release && lifted.is_none() && body.tags[c] == Tag::CallValue)
                .then(|| self.closure_call(body, c))
                .flatten();

            let Some((def, targs)) = hd_tir::inline::known_call(body, c)
                .and_then(|callee| match callee {
                    Callee::Item { def, targs } => Some((def, targs)),
                    Callee::TraitMethod { .. } => self.impl_target(&callee),
                })
                .or(lifted.as_ref().map(|l| (body.item, l.0)))
                .or(closure
                    .as_ref()
                    .map(|k| (k.item, self.pool().list(&[k.ty]))))
            else {
                continue;
            };
            // A bang Call constructs a cold suspension; only Await runs its
            // body here. Preserve constructors even when inlining is preferred.
            if lifted.is_none()
                && closure.is_none()
                && body.tags[c] != Tag::Await
                && self.suspends(def)
            {
                continue;
            }
            let key = Key::new(def, targs, lifted.is_some(), closure.is_some());
            let hint = self.hint(key);
            // Apply this credit only to the original site, never while
            // preparing a copy. A chain of one-use loops cannot grow
            // each ancestor's memoized copy by its descendants' sizes.
            if let InlineHint::Single(caller) = hint
                && (stack.frames.borrow().len() != 1
                    || body.item != caller
                    || !in_loop
                    || !hd_tir::inline::plain_args(body, c))
            {
                continue;
            }
            // Binding the borrowed inputs in a suspending frame can box
            // arguments that the original call lends from stack slots.
            if matches!(hint, InlineHint::Shared | InlineHint::Single(_))
                && *suspending.get_or_init(|| self.suspends(body.item))
            {
                continue;
            }
            // `.Always` holds at every site, one a copy exposed outside a
            // loop too (a forwarder's call, `Self::forwarded_refs`).
            let always = hint == InlineHint::Always;
            if loops_only
                && !in_loop
                && !always
                && (key.local() || !self.declares_local_reference(def))
            {
                continue;
            }
            if body.tags[c] == Tag::DefaultCall
                && self.checked_body(def).is_some_and(|(body, _)| {
                    hd_mono::defaults::constant(body, self.pool().target()).is_some()
                })
            {
                // Collection specializes the callee on scalar defaults.
                // Keep that marker until it has folded those decisions.
                continue;
            }
            if hint == InlineHint::Default && !hd_tir::inline::plain_args(body, c) {
                continue;
            }
            // A flag method's call copies its solved value, even its own
            // call inside its body.
            let folded = match self.flag_site(key, stack.solving) {
                FlagSite::Folded(copy) => Some(*copy),
                FlagSite::Kept => continue,
                FlagSite::Plain => None,
            };
            // A cycle is a call of an instance already on the stack. A
            // function at other type arguments is another instance (a
            // derived flag asking a member's), up to `MAX_DEPTH` copies of
            // one function, collection's own bound on instance nesting,
            // which stops a polymorphic recursion's ever-larger types.
            if folded.is_none()
                && let Some(at) = stack.cycle(def, targs, key.local())
            {
                self.found_stack_cycle(stack, at);
                continue;
            }
            let ordinary = match folded {
                Some(copy) => Some(copy),
                None => self.callee_copy(key, stack).await,
            };
            let Some((mut copy, callee_hash)) = ordinary else {
                continue;
            };
            // Only credit a leaf after simplifying its own calls. Copying
            // an outer driver instead of the inner leaf keeps the hot call
            // and can lose the inner loop's load and ownership proofs.
            // cost: one pass over the prepared copy at its sole site.
            if matches!(hint, InlineHint::Single(_))
                && (0..copy.len()).any(|i| copy.ty[i] != Ty::NEVER && self.lowers_to_call(&copy, i))
            {
                continue;
            }
            // A copy made for another caller may call one on the way down.
            if let Some(at) = self.calls_active(&copy, stack) {
                self.found_stack_cycle(stack, at);
                self.found_cycle(&[(def, Some(targs))]);
                continue;
            }
            // Keep borrowed bindings, with their call-site loan boundary,
            // when the existing plain-memory void allowance fits. Unlike
            // direct writer substitution, this needs no plain-root proof.
            let borrowed_writer = self.memo().is_some() && self.borrowed_writer(&copy);
            if !self.fits_call(body, c, &mut copy) {
                continue;
            }
            let writer_refs = self
                .scalar_writer_refs(&copy)
                .filter(|&mask| writer_arguments(body, c, mask, writer_origins()));
            if loops_only && !in_loop && !always && writer_refs.is_none() {
                continue;
            }
            // Prefer taking a reader's referent by value when each
            // argument names a place the copy may read once. A small
            // release reader can otherwise keep the reference itself.
            let mut by_ref = 0;
            let result = self.declared(key, &copy);
            let by_value = if hint == InlineHint::Default && self.takes_reference(result, &copy) {
                let may_write = |c: &Callee| self.call_may_write(c);
                let promote = self.by_value(&copy);
                let (mask, counted, rooted) = promote.unwrap_or((0, 0, 0));
                // A referent that holds a `std.rt.Drop` keeps its
                // reference, as a small release reader may; in dev, where
                // none does, the call stays a call. A by-value binding of
                // it borrows only where the passes find nothing that
                // writes or moves around it; elsewhere they copy it, a
                // second owner, which they drop at the copy's end even
                // where a value read from it still lives
                // (`List.swap`'s `self.buffer.at(left)` at `string`).
                let kept = mask & rooted;
                let mask = mask & !kept;
                let writes = self.writes_beyond_cells(&copy);
                let mut args = if promote.is_some() {
                    let effects =
                        caller_effects.get_or_insert_with(|| hd_tir::own::WriteEffects::new(body));
                    hd_tir::own::promote::inline_args(effects, c, counted, writes, &may_write)
                } else if writer_refs.is_some() {
                    fresh_writer_args(body, c, writer_uses())
                } else {
                    0
                };
                // `fits` took each argument for one that lends a place no
                // counted pointer leads to; this site's own arguments
                // decide whether the copy reads through its elements.
                let reads =
                    self.memo().is_some() && self.read_only_refs(&copy, self.site_lends(body, c));
                let (references, bindings) = if reads {
                    args |= captured_read_args(body, c);
                    let effects =
                        caller_effects.get_or_insert_with(|| hd_tir::own::WriteEffects::new(body));
                    let lent = hd_tir::own::promote::lent_shared_args(effects, c);
                    (
                        reference_read_args(body, c),
                        weakened_read_args(body, c) | lent,
                    )
                } else {
                    (0, 0)
                };
                if promote.is_none() {
                    if self.memo().is_none() {
                        continue;
                    }
                    if reads {
                        by_ref = self
                            .reference_params(&copy, true)
                            .unwrap_or_default()
                            .iter()
                            .fold(0, |mask, (k, _)| mask | 1 << k);
                        0
                    } else if self.read_only_refs(&copy, self.assumed_lends()) {
                        // It fit only as such a reader.
                        continue;
                    } else if let Some(mask) = writer_refs {
                        let values =
                            self.writer_values(&copy, body, c, mask, writer_origins()) & args;
                        by_ref = mask & !values;
                        // A writer does not prevent an independent scalar
                        // reader from keeping the call's by-value ABI.
                        values
                    } else if borrowed_writer {
                        // Ordinary owning bindings retain admission/activation;
                        // explicit provenance removes only their own interference.
                        0
                    } else if body.kind != hd_tir::ir::BodyKind::Init
                        && let Some((refs, needs)) = self.forwarded_refs(&copy, Some((def, targs)))
                    {
                        let statics = loan_statics.get_or_init(|| {
                            RefCell::new(crate::static_data::Statics::new(
                                self.pool(),
                                &once,
                                &globals,
                                body,
                            ))
                        });
                        if needs & !self.loan_free(body, c, &mut statics.borrow_mut()) != 0 {
                            continue;
                        }
                        by_ref = refs;
                        0
                    } else if !in_loop {
                        continue;
                    } else {
                        0
                    }
                } else if args & mask != mask || kept != 0 {
                    // A Drop owner keeps its address; other promotable
                    // referents retain the existing call-site checks.
                    let missing = mask & !(args | references | bindings);
                    // A shared reader can keep a field's or call result's
                    // evaluated reference when the existing extent proof
                    // shows no write between its last read and return.
                    // Cost: one existing linear query of this bounded copy;
                    // no new retry, traversal depth or inline budget.
                    let retained = missing != 0
                        && reads
                        && self
                            .reference_extents(&copy, false, None)
                            .is_some_and(|(refs, needs)| missing & !refs == 0 && needs == 0);
                    if (missing != 0 && !retained) || !reads {
                        continue;
                    }
                    by_ref = kept | (mask & !args & !bindings);
                    mask & args
                } else {
                    mask
                }
            } else {
                0
            };
            // Priced at this site, as LLVM's `CallAnalyzer` prices a
            // callee: the copy as the site's arguments simplify it, which
            // is also the copy spliced. A copy that is one known value
            // costs nothing (`collapse`).
            if !always && !matches!(hint, InlineHint::Single(_)) {
                let given = arguments
                    .get_or_init(|| crate::known_variant::Arguments::new(body))
                    .given(body, c);
                let constants = site_constants(body, c);
                let lent = slot_arguments(body, c);
                let fields = if lent == 0 {
                    Vec::new()
                } else {
                    slot_fields(
                        body,
                        c,
                        lends.get_or_init(|| hd_tir::ir::FieldStores::for_lends(body)),
                    )
                };
                if (!given.is_empty() || !constants.is_empty() || !fields.is_empty())
                    && self
                        .simplify_given(&mut copy, &given, &constants, &fields, lent)
                        .is_none()
                {
                    continue;
                }
                let slots = hd_tir::inline::SlotArgs {
                    cost: &self.rows(),
                    slots: hd_tir::inline::slot_params(&copy, lent),
                };
                let mut threshold = self.site_threshold(hint, body, c, &topo, &cold);
                // LLVM getCallsiteCost credits the removed instruction and
                // call penalty. Keep argument evaluation in the price, as
                // the shared bindings still need their address computations.
                if hint == InlineHint::Shared && self.lowers_to_call(body, c) {
                    threshold += 1 + CALL_PENALTY;
                }
                if !self.fits_size_by(&copy, threshold, &slots)
                    && (!self.const_fold() || collapse(self, &copy).is_none())
                {
                    if release
                        && lent != 0
                        && let Some(index) = lends.get()
                    {
                        pending.extend(lent_producers(body, c, index));
                    }
                    continue;
                }
            }
            if by_value != 0 {
                let referent = |t: Ty| {
                    self.lent_referent(t)
                        .or_else(|| self.rooted_referent(t))
                        .unwrap_or(t)
                };
                copy = hd_tir::own::promote::promote(&copy, by_value, referent);
            }
            // A reference parameter whose argument is a plain place names
            // that place in the copy, whatever the hint or the admission
            // above chose: the copy then reads and writes the caller's
            // place as the caller's own code does, so a loop around the
            // call sees one place (#3018).
            let lent = loan_sites.get_or_init(|| hd_tir::inline::loan_sites(body));
            let places = self.place_refs(body, c, &copy, lent) & !by_value;
            let site = Site {
                call: c,
                copy,
                by_value,
                by_ref: by_ref | places,
                places,
                callee: closure.as_ref().is_some_and(|c| !c.captures.is_empty()),
            };
            lifted_sites |= lifted.is_some();
            sites.push((site, lifted.map_or_default(|l| l.1)));
            hashes.push((callee_hash, writer_refs.is_some() || pending.contains(&c)));
        }
        // All of the body's copies in one rebuild; a lifted function's
        // instantiation that only its copied calls used goes.
        let subs = topo.into_inner().map(|t| t.sub);
        let (copied, fresh) = pass(
            || self.names(),
            "inline_bound_calls",
            body,
            |body, rec| {
                rec.given("subs", &subs);
                rec.given("sites", &sites);
                hd_tir::inline::inline_bound_calls_fresh(body, subs, sites)
            },
        )
        .unwrap_or_default();
        let mut fresh = Some(fresh);
        // A body the removal refuses is malformed: the instance verifier
        // rejects it.
        if lifted_sites && copied.contains(&true) {
            let _ = hd_tir::inline::remove_unused_instantiations(body);
            fresh = None;
        }
        let mut writer = false;
        for (_, &(h, scalar_writer)) in copied.iter().zip(&hashes).filter(|(c, _)| **c) {
            k.hash(h);
            writer |= scalar_writer;
        }
        if copied.contains(&true) {
            (k.finish(), true, writer, fresh)
        } else {
            (hash, false, false, fresh)
        }
    }

    fn found_stack_cycle(&self, stack: &Stack, at: usize) {
        if let Some(memo) = self.memo() {
            let mut marked = Vec::new();
            stack.mark_cycle(at, |(def, args)| {
                if let Some(args) = args {
                    marked.push((def, args));
                }
            });
            let cycle: Cycle = stack.frames.borrow()[at..].iter().map(|f| f.0).collect();
            memo.mark(marked, &cycle);
        }
    }

    /// Records where `members`, a run of calls that reaches its first
    /// member again, must break in a release build. An all-`.Always`
    /// cycle is rejected by the package check and none is copied. A mixed
    /// cycle breaks at every function not marked `.Always`, so `.Always`
    /// calls on either side can still be copied.
    /// A frame with no type arguments is the body being inlined into,
    /// which no copy names; its own calls stay calls without a mark.
    fn found_cycle(&self, members: &[Frame]) {
        if let Some(memo) = self.memo() {
            let known = |&(d, a): &Frame| a.map(|a| (d, a));
            let breaks: Vec<Frame> = members
                .iter()
                .copied()
                .filter(|f| self.inline_hint(f.0) != InlineHint::Always)
                .collect();
            let breaks = if breaks.is_empty() { members } else { &breaks };
            let cycle: Cycle = members.iter().map(|f| f.0).collect();
            memo.mark(breaks.iter().filter_map(known), &cycle);
        }
    }

    /// Query each copied call against the indexed active ancestors. Scanning
    /// ancestors first multiplied call depth by copy size on an acyclic chain.
    fn calls_active(&self, body: &Body, stack: &Stack) -> Option<usize> {
        (0..body.len())
            .filter_map(|c| {
                let (def, args) = match hd_tir::inline::known_call(body, c)? {
                    Callee::Item { def, targs } => (def, targs),
                    callee @ Callee::TraitMethod { .. } => self.impl_target(&callee)?,
                };
                stack.exact(def, args)
            })
            .min()
    }

    /// Whether `body` calls `def`, by name or through a trait method's
    /// impl.
    fn calls(&self, body: &Body, def: DefId) -> bool {
        (0..body.len()).any(|c| {
            hd_tir::inline::known_call(body, c)
                .and_then(|callee| match callee {
                    Callee::Item { def, .. } => Some(def),
                    Callee::TraitMethod { .. } => self.impl_target(&callee).map(|(d, _)| d),
                })
                .is_some_and(|d| d == def)
        })
    }

    /// The copy a call of `def` at `targs` inlines, at the call's types,
    /// and its hash (`inline_callee`). A copy is built bottom-up:
    /// the instance's own calls are copied first, as far as their callees
    /// allow. The automatic limit applies to the result, so a function that
    /// only wraps a call of a leaf is a leaf itself once that call is a copy.
    /// An explicit hint applies its limit to the declaration as written,
    /// then honors explicit hints inside its copy even when they grow it.
    /// A function on a cycle of calls the walk finds stays a call. Each
    /// instance is made once per release run; a dev build
    /// makes one per explicit call site. Dev builds consider only explicitly
    /// decorated user functions; release builds also consider ordinary user
    /// functions.
    async fn callee_copy(&self, key: Key, stack: &Stack) -> Option<Inlined> {
        if let Some(memo) = self.memo()
            && let ControlFlow::Break(made) = memo.cached_copy((key.def, key.args))
        {
            memo.note(self, (key.def, key.args));
            return made;
        }
        CopyWait {
            stack,
            key,
            reply: Rc::new(RefCell::new(None)),
        }
        .await
    }

    async fn prepare_callee(&self, key: Key, stack: &Stack) -> Option<Inlined> {
        let (def, targs, hint) = (key.def, key.args, self.hint(key));
        let memo = self.memo();
        if let Some(memo) = memo {
            let made = lock(&memo.inlined).get(&(def, targs)).cloned();
            if made.is_some() || lock(&memo.recursive).contains(&(def, targs)) {
                memo.note(self, (def, targs));
                return made.flatten().and_then(readers::Candidate::ordinary);
            }
        }
        if !key.local()
            && self.const_fold()
            && let Some(c) = self
                .quiet_constant(def, targs, stack)
                .await
                .filter(|(body, _)| self.copy_metadata_fits(def, body))
        {
            if let Some(memo) = memo {
                lock(&memo.inlined).insert(
                    (def, targs),
                    Some(readers::Candidate::Ready(std::sync::Arc::new(c.clone()))),
                );
            }
            return Some(c);
        }
        let instance = self.instance(key);
        let nested = if let Some((copy, hash, _)) =
            instance.as_ref().filter(|c| !hd_tir::inline::leaf(&c.0))
        {
            let mut nested = copy.clone();
            stack.push((def, Some(targs)), hint);
            let h = self.inline_into(&mut nested, *hash, stack).await;
            stack.pop();
            let mut counts = stack.work.get();
            counts.simplified += 1;
            stack.work.set(counts);
            // Judge the copy as the callee's own instance leaves it: its
            // copies folded, and what nothing reads then deleted, as
            // LLVM's CGSCC inliner prices a callee its function pipeline
            // already simplified. A closure only a copied `pass` received
            // goes, and with it what `copyable` refused.
            // A non-leaf structure method already expanded in instance()
            // before this hash was taken. Clean the copied hooks even
            // when inline_into added nothing. Otherwise the site pays
            // for handle factories whose last use just folded away.
            let expanded = h != *hash || (!key.local() && self.structure_method(def));
            self.simplify(&mut nested, expanded, h).map(|h| (nested, h))
        } else {
            None
        };
        let mut delayed = None;
        let made = instance.and_then(|(copy, hash, fits)| {
            if let Some(memo) = memo
                && lock(&memo.recursive).contains(&(def, targs))
            {
                memo.note(self, (def, targs));
                return None;
            }
            // Memory constants keep their ABI boundary unless explicitly Always.
            if self.const_fold()
                && let Some(c) = collapse(self, nested.as_ref().map_or(&copy, |n| &n.0))
            {
                return (hint == InlineHint::Always
                    || !self.memory_value(c.ty[c.sub_root[0] as usize]).0)
                    .then_some((c, nested.as_ref().map_or(hash, |n| n.1)));
            }
            match nested {
                Some((nested, h))
                    if fits
                        && matches!(
                            hint,
                            InlineHint::Auto | InlineHint::Always | InlineHint::Single(_)
                        ) =>
                {
                    Some((nested, h))
                }
                Some((nested, h)) if self.fits(key, &nested) => Some((nested, h)),
                // Charge a tiny one-call forwarding body as well as its
                // scalar writer, rather than losing the known target at
                // each forwarding layer. Memoized copies remain bounded
                // by the sum of those two existing budgets.
                Some((nested, h))
                    if copy_metadata_fits(&nested)
                        && hd_tir::inline::inlinable(&copy, INLINE_THRESHOLD, &self.rows())
                        && copy.tags.iter().filter(|&&tag| tag == Tag::Call).count() == 1
                        && self.scalar_writer_refs(&nested).is_some() =>
                {
                    Some((nested, h))
                }
                _ if fits => Some((copy, hash)),
                other => {
                    if hint == InlineHint::Default && memo.is_some() {
                        let (candidate, h) = other.unwrap_or((copy, hash));
                        delayed = readers::defer(self, candidate, h);
                    }
                    None
                }
            }
        });
        // Preparation copies ready callees bottom-up. A remaining suspension
        // point needs its own cancellation boundary; never splice that body
        // into its caller. Cache this proof with the existing prepared copy.
        let made = made.filter(|(body, _)| {
            !body.tags.iter().copied().any(crate::whole::is_point)
                && (hint != InlineHint::Default || copy_metadata_fits(body))
        });
        if let Some(memo) = memo {
            lock(&memo.inlined).insert(
                (def, targs),
                made.clone()
                    .map(std::sync::Arc::new)
                    .map(readers::Candidate::Ready)
                    .or(delayed),
            );
        }
        made
    }

    /// The copy of `def` as the one value it makes, where the folds its
    /// own instance body takes (`OptEnv::prepare_copy`) expose a body
    /// whose effects all stay in its frame (a derived flag's describer
    /// walk, #1445). `None` when those folds change nothing, so every
    /// other callee keeps the ordinary path, or no constant results.
    async fn quiet_constant(
        &self,
        def: DefId,
        targs: TyList,
        stack: &Stack,
    ) -> Option<(Body, Hash128)> {
        let (mut scratch, hash, prepared) = self.prepared(def, targs)?;
        if prepared == hash {
            return None;
        }
        stack.push((def, Some(targs)), self.inline_hint(def));
        let h = self.inline_into(&mut scratch, prepared, stack).await;
        stack.pop();
        let mut c = remade(
            || self.names(),
            "collapse_quiet",
            &scratch,
            |scratch, rec| {
                let quiet = |b: &Body, i: usize| rec.ask("quiet", i, || self.quiet(b, i));
                hd_mono::defaults::collapse_quiet(scratch, &quiet, self.pool().target())
            },
        )?;
        // A derived instance's constant is copied as any function's.
        c.kind = hd_tir::ir::BodyKind::Fn;
        Some((c, h))
    }

    /// The body of `def`, a function with no parameters, at `targs`,
    /// with its types settled, its trait calls chosen, and the folds its
    /// own instance body takes (`OptEnv::prepare_copy`) applied; with
    /// its checked hash and the hash after those folds. Only a function
    /// with no parameters can make one value at every call; its body need
    /// not be one the inliner copies as written.
    fn prepared(&self, def: DefId, targs: TyList) -> Option<(Body, Hash128, Hash128)> {
        let (params, suspends, has_row) = self.signature(def)?;
        if !params.is_empty() || suspends || has_row || self.intrinsic(def).is_some() {
            return None;
        }
        let hash = self.checked_body(def)?.1;
        let pool = self.pool();
        let mut scratch = hd_mono::instantiate(
            pool,
            self,
            def,
            targs,
            Cow::Owned(self.fresh_body(def)?),
            &|t, s, a| self.select_choice(t, s, a),
        );
        if !hd_mono::settled(pool, &scratch, false) {
            return None;
        }
        let prepared = self.prepare_copy(&mut scratch, hash);
        Some((scratch, hash, prepared))
    }

    /// What a call of `def` at `targs` copies when it is a flag method
    /// (`annot.bound.recursive.flag`) in a release build that folds
    /// constants: the value `hd_opt::whole::solve_flags` gives it, solved
    /// with every flag it reaches on first ask. Dev keeps every call, and
    /// its runtime flag answers a re-entry.
    fn flag_site(&self, key: Key, solving: bool) -> FlagSite {
        let (Some(memo), false) = (self.memo(), key.local()) else {
            return FlagSite::Plain;
        };
        let (def, targs) = (key.def, key.args);
        if !self.const_fold() || !crate::whole::is_flag_method(self, def, targs) {
            return FlagSite::Plain;
        }
        let solved = || {
            lock(&memo.flags).get(&(def, targs)).map(|s| {
                s.1.clone()
                    .map_or(FlagSite::Plain, |c| FlagSite::Folded(Box::new(c)))
            })
        };
        if let Some(site) = solved() {
            memo.note(self, (def, targs));
            return site;
        }
        if solving {
            return FlagSite::Kept;
        }
        // The solve's reads, which a caller of any flag it solved reads.
        self.reads_open();
        let solved_now = self.solve_flags_from((def, targs), memo);
        let reads = self.reads_close();
        let mut all = lock(&memo.reads);
        for key in solved_now {
            all.entry(key).or_insert_with(|| reads.clone());
        }
        drop(all);
        solved().unwrap_or(FlagSite::Plain)
    }

    /// Solves the flag methods `root` reaches and records each one's copy
    /// in `memo` (`crate::whole::solve_flags`). Each flag's body is its
    /// prepared body with its calls copied, every flag call kept as a
    /// call (`FlagSite::Kept`), then folded; the flags those calls name
    /// are the graph's nodes, found breadth-first. A flag solved before
    /// is no node: its call was copied as its value. Nothing is locked
    /// while solving: each component is solved once per thread that
    /// reaches it before the first insert, so at most the thread count
    /// (`HD_JOBS`, at most 8) times one solve, and once in the common
    /// case. One solve costs one copy and one scan per flag, then
    /// [`crate::whole::solve_flags`]'s bound.
    fn solve_flags_from(&self, root: (DefId, TyList), memo: &Memo) -> Vec<(DefId, TyList)> {
        let mut index: HashMap<(DefId, TyList), u32> = HashMap::default();
        index.insert(root, 0);
        let mut nodes = vec![root];
        let mut bodies: Vec<Option<Body>> = Vec::new();
        // Per node: its flag calls, by instruction, sorted.
        let mut sites: Vec<Vec<(u32, u32)>> = Vec::new();
        let (mut from, mut callees) = (vec![0u32], Vec::new());
        while let Some(&(def, targs)) = nodes.get(bodies.len()) {
            let body = self.prepared(def, targs).and_then(|(mut b, _, prepared)| {
                let hash = run_inline(
                    self,
                    &mut b,
                    prepared,
                    &Stack::new((def, Some(targs)), true, self.inline_hint(def)),
                );
                crate::fact_specialize::after_inline(self, &mut b);
                // Price one expansion on the disposable flag copy.
                // Clean away inlined mutable loans before asking for
                // immutable lengths. No expanded copy is inlined again.
                if b.tags.contains(&Tag::Loop) && b.ty.iter().any(|&ty| self.fact_handle_type(ty)) {
                    self.clean_copy(&mut b);
                    self.simplify(&mut b, true, hash)?;
                    self.flag_lengths(&mut b);
                    if crate::unroll::run(&mut b, self.pool().target()).ok()? {
                        self.clean_copy(&mut b);
                        self.simplify(&mut b, true, hash)?;
                        flag_fields::fold(&mut b, Some(self), self.pool().target());
                    }
                } else {
                    let candidate = flag_fields::candidate(&b);
                    if candidate {
                        self.flag_lengths(&mut b);
                    }
                    b = hd_mono::defaults::specialize(&b, &[], self.pool().target()).unwrap_or(b);
                    if candidate && flag_fields::candidate(&b) {
                        self.clean_copy(&mut b);
                        self.simplify(&mut b, true, hash)?;
                        flag_fields::fold(&mut b, None, self.pool().target());
                    }
                }
                Some(b)
            });
            let mut mine = Vec::new();
            for c in 0..body.as_ref().map_or(0, Body::len) {
                let Some(b) = &body else { break };
                let Some((d, t)) = (b.tags[c] == Tag::Call)
                    .then(|| hd_tir::inline::known_call(b, c))
                    .flatten()
                    .and_then(|callee| match callee {
                        Callee::Item { def, targs } => Some((def, targs)),
                        Callee::TraitMethod { .. } => self.impl_target(&callee),
                    })
                else {
                    continue;
                };
                if !crate::whole::is_flag_method(self, d, t)
                    || lock(&memo.flags).contains_key(&(d, t))
                {
                    continue;
                }
                let j = *index.entry((d, t)).or_insert_with(|| {
                    nodes.push((d, t));
                    index_word(nodes.len() - 1)
                });
                mine.push((index_word(c), j));
            }
            let mut out: Vec<u32> = mine.iter().map(|s| s.1).collect();
            out.sort_stable();
            out.dedup();
            callees.extend(out);
            from.push(index_word(callees.len()));
            bodies.push(body);
            sites.push(mine);
        }
        let site = |i: usize, c: usize| {
            sites[i]
                .binary_search_by_key(&index_word(c), |s| s.0)
                .ok()
                .map(|k| sites[i][k].1)
        };
        let local: Vec<bool> = (0..nodes.len())
            .map(|i| {
                bodies[i].as_ref().is_some_and(|b| {
                    let quiet = |b: &Body, c: usize| {
                        site(i, c).is_some()
                            || self.quiet(b, c)
                            || flag_fields::quiet_address(self, b, c)
                    };
                    hd_mono::defaults::local_only(b, &quiet)
                })
            })
            .collect();
        let mut eval = |i: u32, seed: &dyn Fn(u32) -> Option<bool>| {
            let i = i as usize;
            let calls = |c: usize| {
                site(i, c)
                    .and_then(seed)
                    .map(|v| hd_mono::defaults::Value::Scalar(u64::from(v)))
            };
            let value =
                hd_mono::defaults::value_given(bodies[i].as_ref()?, &calls, self.pool().target())?;
            // ruled out: whole::is_flag_method admits only a `bool` result,
            // and value_given makes a variant only of a `NewVariant`.
            debug_assert!(
                matches!(value, hd_mono::defaults::Value::Scalar(_)),
                "a flag method's value is a variant"
            );
            Some(value != hd_mono::defaults::Value::Scalar(0))
        };
        let values = crate::whole::solve_flags(&from, &callees, &local, &mut eval, &mut 0);
        let mut flags = lock(&memo.flags);
        for (i, &(def, targs)) in nodes.iter().enumerate() {
            let made = values[i].and_then(|v| {
                let value = hd_mono::defaults::Value::Scalar(u64::from(v));
                let mut copy = hd_mono::defaults::constant_copy(bodies[i].as_ref()?, value)?;
                copy.kind = hd_tir::ir::BodyKind::Fn;

                let mut h = StableHasher::new("flag-value");
                h.hash(self.checked_body(def)?.1);
                h.u8(u8::from(v));
                Some((copy, h.finish()))
            });
            match flags.entry((def, targs)) {
                hd_base::hash::hash_map::Entry::Occupied(first) => {
                    debug_assert_eq!(
                        first.get().0,
                        values[i],
                        "flag values differ between solves"
                    );
                }
                hd_base::hash::hash_map::Entry::Vacant(slot) => {
                    slot.insert((values[i], made));
                }
            }
        }
        nodes
    }

    /// The callee's body at the call's types, with its hash, and whether
    /// it inlines as written (`fits`); `None` when no copy of it can
    /// (`inline_callee`; a lifted function's that may copy as written), or
    /// its types do not settle.
    fn instance(&self, key: Key) -> Option<(Body, Hash128, bool)> {
        let (pool, def) = (self.pool(), key.def);
        let (mut copy, mut hash) =
            if !key.local() && self.const_fold() && self.intrinsic(def).is_some() {
                self.constant_intrinsic(key)?
            } else if key.local() {
                if key.lifted {
                    self.lifted_body(def, key.args)?
                } else {
                    self.closure_code(key.args)?
                }
            } else {
                let (copy, hash) = self.inline_callee(def)?;
                let choose = |t, s, a| self.select_choice(t, s, a);
                let copy =
                    hd_mono::instantiate(pool, self, def, key.args, Cow::Owned(copy), &choose);
                (copy, hash)
            };
        // A projection left open names a type the caller's bounds may
        // fix, which the call's type already shows; such a copy waits, as
        // does one an opaque result left poison: the call stays.
        if !hd_mono::settled(pool, &copy, true) {
            return None;
        }
        self.promote_inputs(&mut copy).ok()?;
        if self.const_fold() {
            pass(
                || self.names(),
                "tag_map",
                &mut copy,
                |copy, rec| {
                    crate::tag_map::run(copy, &|ty| {
                        rec.ask("variants", ty, || self.logical_variants(ty))
                    })
                },
            )
            .ok()?;
        }
        if key.local()
            && !(copy_metadata_fits(&copy) && self.priced(&copy, hd_tir::inline::inlinable))
        {
            return None;
        }
        // Expand a structure traversal before applying the same size
        // and reference checks as for any other concrete instance. A
        // traversal that did not expand would just rebind its operands.
        if !key.local() && self.structure_method(def) {
            let prepared = self.prepare_copy(&mut copy, hash);
            if prepared == hash && !hd_tir::inline::leaf(&copy) {
                return None;
            }
            hash = prepared;
        }
        let fits = self.fits(key, &copy);
        Some((copy, hash, fits))
    }

    /// Lower the intrinsics that are constants at concrete types before
    /// branch folding: an integer type's bounds, and whether a type is
    /// `Copy` (`module.rt.ptr.is-copy`), the marker's selection as
    /// collection makes it. No copy of an intrinsic's placeholder HD body
    /// runs.
    fn constant_intrinsic(&self, key: Key) -> Option<(Body, Hash128)> {
        use hd_tir::ir::{BodyKind, TirBuilder};
        let key_name = self.intrinsic(key.def)?;
        let result = hd_mono::subst(self.pool(), self, key.def, key.args, self.result(key.def)?);
        let bits = match key_name.as_str() {
            "int_min" => hd_mono::scalar::integer_bound(result, true, self.pool().target())?,
            "int_max" => hd_mono::scalar::integer_bound(result, false, self.pool().target())?,
            "is_copy" => {
                let &[ty] = self.pool().list_items(key.args) else {
                    return None;
                };
                if self.is_open(ty) {
                    return None;
                }
                let copy = self.decls().sealed().copy;
                u64::from(self.select_choice(copy, ty, TyList::EMPTY).is_some())
            }
            _ => return None,
        };
        let (source, hash) = self.checked_body(key.def)?;
        let syn = source
            .sub_root
            .first()
            .and_then(|&i| source.syn.get(i as usize))
            .copied()?;
        let mut build = TirBuilder::new(key.def, BodyKind::Fn);
        let block = build.open_block();
        let value = build.const_value(result, bits);
        let root = build.close_block(block, Some(value), result, syn);
        let body = build.finish(root, &[]).ok()?;
        Some((body, *hash))
    }

    /// A larger return scope has not proved the call's loan-end
    /// contract for a reference-carrying result. Keep that boundary;
    /// existing raw-budget getters and explicit Always copies retain
    /// their established eligibility.
    fn fits_size(&self, copy: &Body, limit: usize) -> bool {
        self.fits_size_by(copy, limit, &self.rows())
    }

    /// [`Self::fits_size`] with the rows priced by `rows`.
    fn fits_size_by(&self, copy: &Body, limit: usize, rows: &dyn RowCost) -> bool {
        if copy.len() > limit && result_holds_local(self.pool(), copy) {
            return false;
        }
        // Price the chosen instance as well as the raw declaration:
        // rechoose exposes impl identities for the indexed cost query,
        // without another generic-argument unification.
        priced_inline(copy, limit, rows, |callee| self.retained_call_cost(callee))
    }

    /// Whether `copy`, the body of `def` at `targs`, may inline at some
    /// site: priced within the most any site allows
    /// ([`LOCALLY_HOT_THRESHOLD`]; each site then holds it to its own,
    /// [`Self::site_threshold`]), with the reference rule selected by
    /// `def`'s [`InlineHint`]: an ordinary call accepts a getter's
    /// reference parameters ([`Self::takes_reference`]), promoted ones
    /// ([`Self::by_value`]), and release readers that keep them
    /// ([`Self::read_only_refs`]), or that take local references when the
    /// engine asks ([`OptEnv::local_readers`]); `.Auto` accepts them,
    /// and `.Always` has no limit. The checker has already rejected
    /// uncopyable `.Always` bodies.
    fn fits(&self, key: Key, copy: &Body) -> bool {
        let result = self.declared(key, copy);
        match self.hint(key) {
            InlineHint::Default => {
                let release = self.memo().is_some();
                self.fits_size(copy, LOCALLY_HOT_THRESHOLD)
                    && (!self.takes_reference(result, copy)
                        || self.by_value(copy).is_some()
                        || (release
                            && (self.read_only_refs(copy, self.assumed_lends())
                                || self.forwarded_refs(copy, None).is_some()
                                || self.borrowed_writer(copy)
                                || (self.only_local_references(copy)
                                    && self.local_readers()
                                    && self.read_only_refs(copy, u64::MAX)))))
            }
            // A by-value parameter of a type still open waits for the instance:
            // an erased body cannot bind one in a local.
            InlineHint::Shared | InlineHint::Auto => {
                self.fits_size(copy, LOCALLY_HOT_THRESHOLD)
                    && self.reference_params(copy, true).is_some()
            }
            InlineHint::Single(_) => {
                copy_metadata_fits(copy)
                    && hd_tir::inline::copyable(copy)
                    && self.reference_params(copy, true).is_some()
            }
            InlineHint::Always => hd_tir::inline::copyable(copy),
            InlineHint::Never => false,
        }
    }

    /// A fresh decoding of the checker's body of `def`, for the caller to
    /// change, and its hash, when a call of it may inline: a function
    /// with a body of its own, not marked
    /// `@inline(.Never)` or `@cold` (`annot.inline.never`), and that does
    /// not call itself. Driven bang calls use this same preparation path,
    /// but only copies with no remaining suspension point may inline.
    /// Dev builds consider explicitly hinted functions;
    /// release builds consider all functions. `fits` applies the hint's size and
    /// reference policy.
    fn inline_callee(&self, def: DefId) -> Option<(Body, Hash128)> {
        let release = self.memo().is_some();
        let hint = self.item_hint(def);
        let decorated = matches!(hint, InlineHint::Auto | InlineHint::Always);
        if !(release || decorated)
            || self.intrinsic(def).is_some()
            || hint == InlineHint::Never
            || self.frees(def)
        {
            return None;
        }
        let _ = self.signature(def)?;
        let (body, hash) = self.checked_body(def)?;
        // A With can hold many keys in very few instructions. The same
        // metadata bound as literal consumers prevents record width from
        // multiplying by automatic call sites, before a fresh decoding.
        // Explicit hints retain their specified output-driven copy cost.
        if !self.copy_metadata_fits(def, body) {
            return None;
        }
        // Any other derived body (a generated `structure facts` or
        // handle factory) keeps its call, which the facts folds read.
        if body.kind == hd_tir::ir::BodyKind::DeriveInstance && !self.structure_method(def) {
            return None;
        }
        // Defaults that may call other code keep their runtime guard.
        // A fresh whole-local reference can move into the caller: inline_calls
        // relocates its local before frame planning, which still marks any
        // reference escaping the caller as a heap owner.
        if body.kind == hd_tir::ir::BodyKind::Default
            && (hd_mono::default_needs_bracket(body)
                || (self
                    .result(def)
                    .is_some_and(|t| holds_local(self.pool(), t))
                    && !hd_mono::default_returns_new_object(body)))
        {
            return None;
        }
        // LLVM InlineCost separately charges lowered calls which survive
        // the copy. A target runtime transition or a cold callee consumes
        // the automatic budget; a prior fast path stops the entry census.
        // As written, an undecorated or `.Auto` body is priced by size
        // only: whether it copies is judged on its simplified copy
        // (`prepare_callee`), where a closure nothing reads has gone.
        let sized = hd_tir::inline::sized;
        let fits = |limit| {
            priced_by(body, limit, sized, &self.rows(), |callee| {
                self.retained_call_cost(callee)
            })
        };
        let body_fits = match hint {
            InlineHint::Default => self.priced(body, sized),
            // Start bounded shared inputs at the simplified price.
            // The raw declaration already passed copy_metadata_fits.
            InlineHint::Shared | InlineHint::Single(_) => hd_tir::inline::copyable(body),
            InlineHint::Auto => fits(LOCALLY_HOT_THRESHOLD),
            InlineHint::Always => hd_tir::inline::copyable(body),
            InlineHint::Never => false,
        };
        if !body_fits || self.calls(body, def) {
            return None;
        }
        Some((self.fresh_body(def)?, *hash))
    }

    /// Whether an undecorated function's `body`, as written, may copy at
    /// some site ([`priced_by`] with `size`, `inlinable` or only `sized`,
    /// within [`LOCALLY_HOT_THRESHOLD`]).
    fn priced(&self, body: &Body, size: Fits) -> bool {
        priced_by(body, LOCALLY_HOT_THRESHOLD, size, &self.rows(), |callee| {
            self.retained_call_cost(callee)
        })
    }

    /// `key`'s hint: an undecorated function's for a lifted one or a
    /// closure's.
    fn hint(&self, key: Key) -> InlineHint {
        if key.local() {
            InlineHint::Default
        } else {
            self.item_hint(key.def)
        }
    }

    /// Several borrowed addresses can share a caller's frame. A loop
    /// receives that binding only at its sole static use. A result that
    /// carries a reference must retain its original loan boundary.
    /// Cost: linear in the declaration's arity and a metadata-bounded
    /// tag scan. Check the vector lengths before reading any body rows.
    fn item_hint(&self, def: DefId) -> InlineHint {
        let hint = self.inline_hint(def);
        if hint == InlineHint::Default
            && self.local_readers()
            && self.memo().is_some()
            && self
                .result(def)
                .is_some_and(|t| !self.pool().types().has_ref(t))
            && let Some((body, _)) = self.checked_body(def)
            && copy_metadata_fits(body)
        {
            // LLVM InlineCost's LastCallToStaticBonus credits removing
            // the callee. Like Binaryen's one-use rule, keep the existing
            // metadata bound on the declaration. The normal TIR splice
            // remaps locals, returns and argument loans on every entry.
            let Some((params, _, _)) = self.signature(def) else {
                return hint;
            };
            let shared = |&t: &Ty| {
                matches!(
                    self.pool().get(t),
                    TyData::Ref {
                        counted: false,
                        mutable: false,
                        ..
                    }
                )
            };
            if body.tags.contains(&Tag::Loop) {
                if params
                    .iter()
                    .all(|&t| shared(&t) || !self.pool().types().has_ref(t))
                {
                    return self.sole_caller(def).map_or(hint, InlineHint::Single);
                }
                return hint;
            }
            // A derived reader can expand into several shared reads
            // even with only a receiver. Give it the same site budget
            // and reference checks as an explicit shared-input reader.
            if (params.len() > 1 || params.len() == 1 && self.derived_method(def))
                && params.iter().all(shared)
            {
                return InlineHint::Shared;
            }
            hint
        } else {
            hint
        }
    }

    /// Only methods need structure preparation. Zero-argument factories
    /// stay visible to the facts folds.
    fn structure_method(&self, def: DefId) -> bool {
        self.local_readers()
            && self.memo().is_some()
            && self.inline_hint(def) == InlineHint::Default
            && self.derived_method(def)
            && self
                .signature(def)
                .is_some_and(|(params, _, _)| !params.is_empty())
    }

    /// `key`'s declared result: a lifted function's or a closure's is its
    /// copy's.
    fn declared(&self, key: Key, copy: &Body) -> Option<Ty> {
        if key.local() {
            root_type(copy)
        } else {
            self.result(key.def)
        }
    }

    /// A call `c` of a generic local function the body instantiates
    /// (Swift's `apply` of a `function_ref`, `hd_tir::ir::lift`), in a
    /// body at `args`: its instance's arguments, and the environment
    /// binding the copy's captures, its first locals, to the caller's. A
    /// value that reaches the call through a local captures nothing: the
    /// local may outlive the locals it would read.
    fn lifted_call(
        &self,
        body: &Body,
        sets: &[Option<u32>],
        c: usize,
        args: TyList,
    ) -> Option<(TyList, Vec<(u32, u32)>)> {
        let made = known_value(body, sets, c)?;
        let record = body.record(body.data[made as usize][1]);
        let &[start, count, first, own, ..] = record else {
            return None;
        };
        if !body.is_instantiation(made as usize)
            || matches!(
                self.pool().get(body.ty[made as usize]),
                TyData::Fn { suspends: true, .. }
            )
            || body.call_providers(c) != hd_tir::ir::Providers::None
            || (count > 0 && made != body.data[c][0])
        {
            return None;
        }
        let sub = body.data[made as usize][0];
        let at = self.lifted_args(
            body.item,
            args,
            [
                sub,
                first,
                own,
                record.get(4).copied().unwrap_or(TyList::EMPTY.0),
            ],
        )?;
        let environment = (0..count).map(|j| (j, body.cap_local[(start + j) as usize].raw()));
        Some((at, environment.collect()))
    }

    /// The closure `CallValue` `c` calls when its own type names it, so
    /// collection already calls its code directly (`Target::KnownClosure`,
    /// `crates/hd_opt/DESIGN.md`, "Calling Known Closures Directly"), and
    /// a copy of that code can stand for the call (#2910): a literal of a
    /// non-generic item, that does not suspend, and captures only
    /// numbers, `bool`s and `char`s, which count nothing: by value, or
    /// shared through a cell the copy writes as the code would (#3141,
    /// `hd_tir::inline::bind_captures`). A call through a reference to it passes
    /// no value the copy could read captures from, so it copies only a
    /// closure with no captures. This is LLVM's inliner on a call that
    /// became direct, as its CGSCC pass revisits one (`InlinerPass` on
    /// `CallBase::getCalledFunction`), with the closure's captures read
    /// from its value, as a Rust closure's call through `Fn::call` or
    /// `FnMut::call_mut` reads its upvars from `self`.
    fn closure_call(&self, body: &Body, c: usize) -> Option<KnownClosure> {
        if body.tags[c] != Tag::CallValue || body.call_providers(c) != hd_tir::ir::Providers::None {
            return None;
        }
        let pool = self.pool();
        let mut ty = body.value_ty(body.data[c][0])?;
        let mut through_ref = false;
        if let TyData::Ref { inner, .. } = pool.get(ty) {
            (ty, through_ref) = (inner, true);
        }
        let TyData::Closure {
            item,
            args,
            sig,
            captures,
            ..
        } = pool.get(ty)
        else {
            return None;
        };
        let captures = pool.list_items(captures).to_vec();
        let plain = captures
            .iter()
            .all(|&t| matches!(pool.get(t), TyData::Prim(p) if p != hd_types::Prim::String));
        (args == TyList::EMPTY
            && plain
            && (captures.is_empty() || !through_ref)
            && (captures.is_empty() || !self.closure_shares(ty) || in_frame(body, c))
            && matches!(
                pool.get(sig),
                TyData::Fn {
                    suspends: false,
                    ..
                }
            ))
        .then_some(KnownClosure { ty, item, captures })
    }

    /// The threshold of call `c` of `body` for a callee with `hint`, as
    /// LLVM's `InlineCostCallAnalyzer::updateThreshold` sets it: the
    /// hint's ([`INLINE_THRESHOLD`] or [`HINT_THRESHOLD`]), raised to
    /// [`LOCALLY_HOT_THRESHOLD`] at a locally hot site and lowered to
    /// [`COLD_SITE_THRESHOLD`] at a cold one, and every site of a `@cold`
    /// caller held to [`OPT_SIZE_THRESHOLD`]. A site's frequency per entry
    /// of its caller is the static estimate [`LOOP_TRIP_ESTIMATE`] per
    /// loop around it; a site is cold in an arm that ends in a call that
    /// never returns (`hd_tir::inline::cold_rows`). A `@cold` callee is
    /// never copied at all (`annot.inline.never`), which is stricter than
    /// LLVM's `ColdThreshold` for one.
    ///
    /// cost: one walk out through the site's loops, on the round's
    /// topology and cold rows, each built once per round.
    fn site_threshold(
        &self,
        hint: InlineHint,
        body: &Body,
        c: usize,
        topo: &OnceCell<hd_tir::ir::Topology>,
        cold: &OnceCell<Vec<bool>>,
    ) -> usize {
        if cold.get_or_init(|| hd_tir::inline::cold_rows(body))[c] {
            return COLD_SITE_THRESHOLD;
        }
        if self.cold_item(body.item) {
            return OPT_SIZE_THRESHOLD;
        }
        let base = match hint {
            InlineHint::Default | InlineHint::Never => INLINE_THRESHOLD,
            InlineHint::Shared | InlineHint::Single(_) | InlineHint::Auto | InlineHint::Always => {
                HINT_THRESHOLD
            }
        };
        let loops = &topo.get_or_init(|| hd_tir::ir::Topology::new(body)).loop_of;
        let mut frequency = 1u64;
        let mut at = loops[c];
        while at != hd_tir::ir::NONE && frequency < HOT_RELATIVE_FREQUENCY {
            frequency = frequency.saturating_mul(LOOP_TRIP_ESTIMATE);
            at = loops[at as usize];
        }
        if frequency >= HOT_RELATIVE_FREQUENCY {
            base.max(LOCALLY_HOT_THRESHOLD)
        } else {
            base
        }
    }

    /// The copy a [`Key::closure`] key with arguments `args` inlines: the
    /// closure's code ([`OptEnv::closure_body`]) with its captures
    /// read from the closure value, its last parameter
    /// (`hd_tir::inline::bind_captures`).
    fn closure_code(&self, args: TyList) -> Option<(Body, Hash128)> {
        let pool = self.pool();
        let &[ty] = pool.list_items(args) else {
            return None;
        };
        let TyData::Closure { captures, .. } = pool.get(ty) else {
            return None;
        };
        let (mut copy, hash, shared) = self.closure_body(ty)?;
        let captures = pool.list_items(captures).to_vec();
        if !captures.is_empty() {
            // A shared capture's member is its cell's address, a `*mut`
            // to the cell object as the closure's own environment holds a
            // heap cell's: an access through it crosses the cell, so it
            // takes the cell's borrow check (`ref.excl.alias.shared-variable`,
            // `ref.excl.alias.conflict`), as the closure's code does. The
            // closure value the call lends holds the cell for the copy's
            // run, so the passes borrow the address and count nothing.
            let members: Vec<Ty> = (captures.iter().zip(&shared))
                .map(|(&t, &cell)| {
                    if cell {
                        pool.reference(t, true, true)
                    } else {
                        t
                    }
                })
                .collect();
            let fields: Vec<Ty> = std::iter::once(Ty::I32)
                .chain(members.iter().copied())
                .collect();
            let repr = pool.intern_ty(&TyData::Adt(
                hd_types::AdtId::Product { rest: false },
                pool.list(&fields),
            ));
            hd_tir::inline::bind_captures(&mut copy, ty, repr, &captures, &members)?;
        }
        Some((copy, hash))
    }

    /// Simplifies `copy`, a callee's copy for one call site, under what
    /// the site's arguments give its parameters: each constant replaces
    /// its parameter's reads (`constants`,
    /// [`hd_tir::inline::substitute_constants`]); scalar replacement
    /// ([`OptEnv::clean_copy`]) lets what the copy reads through its
    /// own bindings reach the parameters; the tag tests the given
    /// variants decide go to their known arms
    /// ([`crate::known_variant::run_given`]); and the folder folds what
    /// the constants decide and sweeps what that leaves unreached. The
    /// copy then costs what it will cost at this site, and is what the
    /// site splices, as LLVM's `InlineCost` prices a callee under the
    /// call's constant arguments (`CallAnalyzer`).
    ///
    /// cost: linear in the copy, once per site with a known argument.
    fn simplify_given(
        &self,
        copy: &mut Body,
        given: &[crate::known_variant::Given],
        constants: &[(u32, Ty, u64)],
        fields: &[hd_tir::inline::SlotField],
        lent: u64,
    ) -> Option<()> {
        let pool = self.pool();
        let scalar = |t: Ty| matches!(pool.get(t), TyData::Prim(p) if p != hd_types::Prim::String);
        let mut substituted = hd_tir::inline::substitute_constants(copy, constants, &scalar) != 0;
        let writes = |c: &Callee| self.call_may_write(c);
        if !given.is_empty() || !fields.is_empty() {
            self.clean_copy(copy);
        }
        if !fields.is_empty() {
            let slots = hd_tir::inline::slot_params(copy, lent);
            substituted |= hd_tir::inline::substitute_fields(copy, fields, &slots, &scalar) != 0;
        }
        let decided = !given.is_empty()
            && pass(
                || self.names(),
                "known_variant_given",
                copy,
                |copy, rec| {
                    rec.given("given", given);
                    let writes = |c: &Callee| rec.ask("writes", c, || writes(c));
                    crate::known_variant::run_given(copy, &writes, given, self.pool().target())
                },
            );
        if (substituted || decided)
            && let Some(folded) =
                hd_mono::defaults::fold(copy, &|_| None, true, self.pool().target())
        {
            *copy = folded;
        }
        // Generic copies retain their joins until the site's facts have
        // had their chance to remove them. Thread only the surviving exits.
        self.thread_copy(copy)
    }

    /// Folds what `body` reads of built-once data (`crate::static_data`):
    /// a constant field becomes the constant; an item's function becomes
    /// its reference, which [`Self::direct_item_calls`] calls directly;
    /// and a call through a closure field becomes a copy of the closure's
    /// code, where it fits as a literal closure's copy does in
    /// [`Self::inline_into`], taking each reference argument itself when
    /// it only reads through it. The read a copied call no longer needs
    /// goes ([`drop_dead_reads`]). Returns a hash per source datum used;
    /// empty when nothing changed.
    ///
    /// cost: one pass over the instructions; each source's closure code is
    /// extracted once per body, and all copies splice in one rebuild.
    fn fold_static(&self, body: &mut Body) -> Vec<Hash128> {
        use crate::static_data::Statics;
        // Built-once data is a handle call's or a top-level binding's.
        let global_read = |i: usize| {
            let w = body.data[i][0];
            body.tags[i] == Tag::Read
                && w & place::BARE_LOCAL == 0
                && body.extra.get(w as usize + 1) == Some(&place::ROOT_GLOBAL)
        };
        if !body.tags.contains(&Tag::Call) && !(0..body.len()).any(global_read) {
            return Vec::new();
        }
        let once = |def, args| self.once_body(def, args);
        let globals = |def| self.constant_global(def);
        let statics = Statics::new(self.pool(), &once, &globals, body);
        self.fold_from(body, statics)
    }

    fn fold_from(
        &self,
        body: &mut Body,
        mut statics: crate::static_data::Statics<'_>,
    ) -> Vec<Hash128> {
        use crate::static_data::Leaf;
        let n = body.len();
        // The call each value is the callee of.
        let mut callee_of = vec![hd_tir::ir::NONE; n];
        for (i, &tag) in body.tags.iter().enumerate() {
            if tag == Tag::CallValue
                && body.call_providers(i) == hd_tir::ir::Providers::None
                && let Some(v) = Ref(body.data[i][0]).as_inst()
            {
                callee_of[v.0 as usize] = index_word(i);
            }
        }
        let mut used: Vec<(usize, u32)> = Vec::new();
        let mut strings = HashMap::default();
        let mut codes = Vec::new();
        for i in 0..n {
            // As in defaults::switched, keep only the selected edge of
            // a switch whose discriminant became a scalar static load.
            // Leave the operand and its evaluation in place.
            if body.tags[i] == Tag::SwitchInt
                && !used.is_empty()
                && let Some((_, bits)) = statics.literal(body, body.data[i][0])
                && let Some((&default, pairs)) = body.record(body.data[i][1]).split_last()
                && !pairs.is_empty()
            {
                let arm = pairs
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .find(|case| u64::from(case[0]) == bits & u64::from(u32::MAX))
                    .map_or(default, |case| case[1]);
                if let Some(&ty) = body.ty.get(arm as usize)
                    && (ty != Ty::NEVER || matches!(body.ty[i], Ty::VOID | Ty::NEVER))
                {
                    body.data[i][1] = body.push_record(&[arm]);
                }
            }
            if body.tags[i] != Tag::Read
                || body.data[i][1] == hd_tir::ir::ReadMode::Move as u32
                || body.data[i][0] & place::BARE_LOCAL != 0
            {
                continue;
            }
            let Some(place) = body.decode_place(body.data[i][0]) else {
                continue;
            };
            let leaf = statics.leaf(body, &place);
            let Some(leaf) = leaf else {
                continue;
            };
            match leaf {
                Leaf::Const { source, ty, bits } if ty == body.ty[i] => {
                    let Ok(k) = u32::try_from(body.consts.len()) else {
                        continue;
                    };
                    // String bits index the producing body's table. Copy
                    // the bytes at most once per distinct source literal.
                    let bits = if ty == Ty::STRING {
                        let Some(text) = usize::try_from(bits)
                            .ok()
                            .and_then(|at| statics.sources[source].body.strings.get(at))
                        else {
                            continue;
                        };
                        *strings.entry((source, bits)).or_insert_with(|| {
                            let index = body.strings.len() as u64;
                            body.strings.push(text.clone());
                            index
                        })
                    } else {
                        bits
                    };
                    body.consts.push((ty, bits));
                    let identity = body
                        .push_record(&[hd_tir::ir::Coercion::Identity as u32, hd_tir::ir::NONE]);
                    body.tags[i] = Tag::Coerce;
                    body.data[i] = [Ref::konst(k).0, identity];
                    used.push((source, index_word(i)));
                }
                Leaf::Item { source, row } => {
                    let from = &statics.sources[source].body;
                    let r = row as usize;
                    if from.ty[r] != body.ty[i] {
                        continue;
                    }
                    let [a, w] = from.data[r];
                    let (a, w) = (from.record(a).to_vec(), from.record(w).to_vec());
                    let (a, w) = (body.push_record(&a), body.push_record(&w));
                    body.tags[i] = Tag::ItemRef;
                    body.data[i] = [a, w];
                    used.push((source, row));
                }
                Leaf::Code { source, sub } if callee_of[i] != hd_tir::ir::NONE => {
                    codes.push((callee_of[i] as usize, i, source, sub));
                }
                Leaf::Const { .. } | Leaf::Code { .. } => {}
            }
        }
        let mut made: HashMap<(usize, u32), Option<Body>> = HashMap::default();
        let mut sites = Vec::new();
        let mut dead = Vec::new();
        for (call, read, source, sub) in codes {
            let code = made.entry((source, sub)).or_insert_with(|| {
                let from = &statics.sources[source].body;
                let budget = COPY_METADATA_BUDGET;
                let mut code = hd_tir::inline::function_body(from, sub as usize, budget)?;
                code.kind = hd_tir::ir::BodyKind::Fn;
                // Select bound calls before checking the copy's reference uses.
                hd_tir::inline::rechoose(&mut code, &|t, s, a| self.select_choice(t, s, a));
                let generic = (0..code.len())
                    .any(|i| code.tags[i] == Tag::Closure && code.is_instantiation(i));
                (!generic && hd_tir::inline::inlinable(&code, INLINE_THRESHOLD, &self.rows()))
                    .then_some(code)
            });
            let Some(mut copy) = code.clone() else {
                continue;
            };
            let params = hd_tir::own::params(&copy);
            if params
                .iter()
                .any(|&local| self.is_open(copy.local_ty[local as usize]))
            {
                continue;
            }
            let references: Vec<_> = params
                .iter()
                .enumerate()
                .filter_map(|(k, &local)| {
                    self.reference(copy.local_ty[local as usize])
                        .then_some((k, copy.local_ty[local as usize]))
                })
                .collect();
            // The copy takes each reference argument itself where its
            // loans keep their extent ([`Self::reference_extents`]), as a
            // reader's copy does where it only reads through them.
            let mask = references.iter().fold(0u64, |mask, &(k, _)| mask | 1 << k);
            let extents = (!references.is_empty())
                .then(|| self.reference_extents(&copy, false, None))
                .flatten();
            let substituted = references.is_empty()
                || extents.is_some_and(|(_, needs)| {
                    needs == 0 || needs & !self.loan_free(body, call, &mut statics) == 0
                })
                || self.read_only_reference_inputs(&references, &copy, self.site_lends(body, call));
            if !substituted || !self.fits_call(body, call, &mut copy) {
                continue;
            }
            sites.push(Site {
                call,
                copy,
                by_value: 0,
                by_ref: mask,
                places: 0,
                callee: false,
            });
            dead.push(body.data[read][0]);
            used.push((source, sub));
        }
        if !sites.is_empty() {
            sites.sort_stable_by_key(|site| std::cmp::Reverse(site.call));
            let copied = hd_tir::inline::inline_calls(body, sites).unwrap_or_default();
            if copied.contains(&true) {
                if cfg!(debug_assertions) {
                    statics.refresh(body);
                }
                drop_dead_reads(body, &dead, &mut |b, root| {
                    let ty = match root {
                        hd_tir::ir::PlaceRoot::Local(l) => b.local_ty.get(l.idx()).copied(),
                        hd_tir::ir::PlaceRoot::Value(v) => b.value_ty(v.0),
                        _ => None,
                    };
                    ty.is_some_and(|t| {
                        matches!(self.pool().get(t), TyData::Ref { counted: false, .. })
                            || !self.counted_value(t)
                    }) || statics.built_once(b, root)
                });
            }
        }
        if used.is_empty() {
            return Vec::new();
        }
        // A built-once body's call whose record nothing reads any more
        // goes, where building it runs no code (`crate::unused`).
        statics.refresh(body);
        let (inert, asked) = statics.inert_calls(body);
        if inert.contains(&true)
            && crate::unused::drop_unused(body, &|_, i| inert.get(i) == Some(&true))
        {
            used.extend(asked.into_iter().map(|source| (source, u32::MAX)));
        }
        used.sort_stable();
        used.dedup();
        used.iter()
            .map(|&(source, at)| {
                let mut h = StableHasher::new("static-datum");
                h.hash(statics.sources[source].hash);
                h.u32(at);
                h.finish()
            })
            .collect()
    }

    fn copy_metadata_fits(&self, def: DefId, body: &Body) -> bool {
        self.inline_hint(def) != InlineHint::Default || copy_metadata_fits(body)
    }

    /// Whether a parameter of `def` at `targs` is, or may be in an
    /// instance, a reference, unless `def` is a reference getter. A copy
    /// binds a parameter in a local, and a reference held in a local was
    /// counted, and made a local it points at a counted cell, where a call
    /// lends both; so a callee that takes one stays a call (#856: copying
    /// `StringBuilder.push` into a loop made `string_build` 40% slower).
    /// A getter's declared result, `result`, holds a local reference,
    /// which borrows from its one reference parameter (`ref.dep.elide`):
    /// the call already keeps that local alive over the result's uses, so
    /// the copy's binding points into a frame slot with no count
    /// (`crates/hd_wasm/DESIGN.md` §23.38).
    fn takes_reference(&self, result: Option<Ty>, copy: &Body) -> bool {
        let Some(refs) = self.reference_params(copy, false) else {
            return true;
        };
        let getter = result.is_some_and(|r| holds_local(self.pool(), r));
        refs.len() > 1 || (refs.len() == 1 && !getter)
    }

    /// The parameters a copy of `def` at `targs` takes by value (#1151;
    /// bit k: parameter k), in dev and release builds alike, when each of its reference parameters
    /// has a referent a copy may take by value (`lent_referent`) and
    /// `copy` only reads through it
    /// (`hd_tir::own::promote::read_only_params`). The copy then binds the
    /// referent's value, not the address, and no cell follows
    /// (`crates/hd_wasm/DESIGN.md` §23.40). The binding is an
    /// ordinary read of the caller's place, before the passes, so a
    /// counted referent's count is theirs to decide: a temporary's moves
    /// into the copy, and a local that stays unchanged lends it. So a dev
    /// build copies std's `&self` readers as it copies its `self` ones
    /// (#1167): `part.len()` binds `part`'s value, which borrows, where a
    /// call would address the local and count it.
    ///
    /// With the mask, the parameters among them whose referents hold
    /// counted parts (`OptEnv::counted_referent`), and those whose
    /// referents hold a `std.rt.Drop` value (`OptEnv::rooted_referent`).
    fn by_value(&self, copy: &Body) -> Option<(u64, u64, u64)> {
        let (mut mask, mut counted, mut rooted) = (0, 0, 0);
        for (k, t) in self.reference_params(copy, false)? {
            if self.lent_referent(t).is_some() {
                if self.counted_referent(t) {
                    counted |= 1 << k;
                }
            } else {
                // Kept a reference, or the call stays a call
                // ([`OptEnv::rooted_referent`]).
                self.rooted_referent(t)?;
                rooted |= 1 << k;
                counted |= 1 << k;
            }
            mask |= 1 << k;
        }
        (mask != 0
            && hd_tir::own::promote::read_only_params(copy, mask, &|c| self.call_reads(c)) == mask)
            .then_some((mask, counted, rooted))
    }

    /// Whether `copy`'s result may hold a count. Inlined, a reader that
    /// returns one read from an element of a place a counted pointer
    /// leads to makes its caller count that pointer too (awfy-cd's
    /// `Vector[T].at` on a closure's counted vector: +216,912 count
    /// operations), where the call counts only the result.
    fn counted_result(&self, copy: &Body) -> bool {
        root_type(copy).is_none_or(|t| self.counted_value(t))
    }

    /// A small release copy may keep its reference parameters when it
    /// only reads through them, or through their elements too
    /// (`self.cells[self.at]`) where its result holds no count or the
    /// argument is in `lends` ([`Self::uncounted_lends`]; a callee's own
    /// rule takes every argument for one). Unlike
    /// promotion, this preserves each address and its lifetime,
    /// including an open or uncopyable referent.
    /// Whether `copy` may write memory a call argument could lend: any
    /// write but one through a bound capture cell
    /// (`hd_tir::inline::writes_beyond_cells`, `ref.excl.alias.shared-variable`,
    /// `ref.excl.alias.conflict`), whose variable a lent `&T` reaches only
    /// under a run-time loan the write would break.
    fn writes_beyond_cells(&self, copy: &Body) -> bool {
        let may_write = |callee: &Callee| self.call_may_write(callee);
        let cell = |ty| {
            matches!(
                self.pool().get(ty),
                TyData::Ref {
                    mutable: true,
                    counted: true,
                    ..
                }
            )
        };
        hd_tir::inline::writes_beyond_cells(copy, &may_write, &cell)
    }

    fn read_only_refs(&self, copy: &Body, lends: u64) -> bool {
        let Some(refs) = self.reference_params(copy, true) else {
            return false;
        };
        self.read_only_reference_inputs(&refs, copy, lends)
    }

    fn read_only_reference_inputs(&self, refs: &[(usize, Ty)], copy: &Body, lends: u64) -> bool {
        if self.writes_beyond_cells(copy) {
            return false;
        }
        let shared = |ty| matches!(self.pool().get(ty), TyData::Ref { mutable: false, .. });
        // A mutable-reference parameter establishes its call loan even
        // if this particular body only reads it. Keep that boundary.
        if refs.iter().any(|(_, ty)| !shared(*ty)) {
            return false;
        }
        let mask = refs.iter().fold(0, |mask, (k, _)| mask | 1 << k);
        let params = hd_tir::own::params(copy);
        let parameter = |local| params.iter().position(|&p| p == local);
        // A constant (a match on a literal) reads no parameter.
        let value_parameter = |value| {
            Ref(value)
                .as_inst()
                .and_then(|v| copy.local_read(v.0 as usize))
                .and_then(|local| parameter(local.raw()))
        };
        let mut read = 0;
        for i in 0..copy.len() {
            if copy.tags[i] == Tag::Call
                && let Some(inputs) = copy.callee(i).as_ref().and_then(|c| self.call_reads(c))
            {
                for (k, &arg) in copy.call_args(i).iter().take(64).enumerate() {
                    if inputs & (1 << k) != 0
                        && let Some(param) = value_parameter(arg)
                    {
                        read |= 1 << param;
                    }
                }
            }
            let param = if copy.tags[i] == Tag::Read {
                let place = copy.view(copy.data[i][0]);
                if place.steps(copy).next() == Some(hd_tir::ir::Proj::Deref) {
                    match place.root {
                        hd_tir::ir::Root::Local(local) => parameter(local),
                        hd_tir::ir::Root::Value(value) => value_parameter(value),
                        _ => None,
                    }
                } else {
                    None
                }
            } else if copy.tags[i] == Tag::Match {
                value_parameter(copy.data[i][0])
            } else {
                None
            };
            if let Some(param) = param {
                read |= 1 << param;
            }
        }
        // An unused receiver still has its argument's loan/view cleanup
        // contract. This fallback requires an actual read through each
        // reference, rather than treating a constant body as a reader.
        let through =
            hd_tir::own::promote::read_through_params(copy, mask, &|c| self.call_reads(c));
        mask != 0
            && read & mask == mask
            && if self.counted_result(copy) {
                hd_tir::own::promote::read_only_params(copy, mask, &|c| self.call_reads(c))
                    | (through & lends)
            } else {
                through
            } == mask
    }

    /// The arguments of call `call` in `body` whose element a counted
    /// result may be read from ([`OptEnv::local_readers`]): those that
    /// lend a local place, or none.
    fn site_lends(&self, body: &Body, call: usize) -> u64 {
        if self.local_readers() {
            self.uncounted_lends(body, call)
        } else {
            0
        }
    }

    /// The lends a callee's own rule assumes of its calls: every
    /// argument's where the site decides ([`Self::site_lends`]), none
    /// where it does not.
    fn assumed_lends(&self) -> u64 {
        if self.local_readers() { u64::MAX } else { 0 }
    }

    /// The arguments of call `call` in `body` that lend a place no
    /// counted pointer leads to (bit k: argument k): a local reference
    /// read from a local, or a local's own place, reached through at most
    /// that local's reference, each perhaps weakened to a shared one.
    /// Read through such an argument, an element keeps its owner alive
    /// without a count. Cost: one step per argument.
    fn uncounted_lends(&self, body: &Body, call: usize) -> u64 {
        let local_reference = |l: u32| self.local_reference_type(body.local_ty[l as usize]);
        hd_tir::own::promote::arg_mask(hd_tir::inline::arguments(body, call), |_, arg| {
            let Some(mut i) = Ref(arg).as_inst().map(|v| v.0 as usize) else {
                return false;
            };
            if body.tags[i] == Tag::Coerce
                && body.record(body.data[i][1]).first()
                    == Some(&(hd_tir::ir::Coercion::Weaken as u32))
            {
                let Some(source) = Ref(body.data[i][0]).as_inst() else {
                    return false;
                };
                i = source.0 as usize;
            }
            match body.tags[i] {
                Tag::Read => body.local_read(i).is_some_and(|l| local_reference(l.raw())),
                Tag::Ref => {
                    let p = body.view(body.data[i][0]);
                    let hd_tir::ir::Root::Local(l) = p.root else {
                        return false;
                    };
                    let mut steps = p.steps(body);
                    (steps.next() != Some(Proj::Deref) || local_reference(l))
                        && steps.all(|step| step != Proj::Deref)
                }
                _ => false,
            }
        })
    }

    /// A release forwarder's reference parameters, which its copy takes
    /// as the call's own arguments (`Site::by_ref`), and those whose
    /// arguments must take no loan ([`Self::reference_extents`]). A
    /// forwarder's only work is one call, whose result it gives: a direct
    /// call (`get` over `get_ref`), or one through a function value it
    /// reads through a reference parameter, as a method over a record of
    /// functions does (`(self.f)(x)`). It only reads through each
    /// reference parameter, or passes it on once, whole or reborrowed
    /// (`(*(*self)).hash(state)`); a `&mut` one too, whose loan the inner
    /// call then holds exactly as the outer call did. Copying it replaces
    /// one call with another, so it adds no code: LLVM's inliner on a
    /// wrapper, and rustc's MIR inliner on a forwarding shim. `None` for
    /// any other copy. A module's init runs once, so a copy there would
    /// save one call, once: the call stays, as GCC's inliner, in a
    /// function executed once, copies only what shrinks it. `outer` is the
    /// call site's callee and type arguments. `None` asks only whether a
    /// copy is a forwarder, its references aside.
    fn forwarded_refs(&self, copy: &Body, outer: Option<(DefId, TyList)>) -> Option<(u64, u64)> {
        self.reference_extents(copy, true, outer)
    }

    /// The reference parameters of `copy` (bit k: parameter k),
    /// and those whose arguments must take no loan for the copy to take
    /// each argument itself (`Site::by_ref`). A call lends an argument
    /// until it returns; a copy lends it until the last use of the last
    /// value derived from it: a whole read of it, a reference into its
    /// referent, a same-value coercion, or a block or decision whose value
    /// one is. One that flows out of the copy lives on in the caller. So
    /// where a write (a call that may write among them) follows the last
    /// use, the argument must take no loan at the site
    /// (`Self::loan_free`). A use of another kind ends nowhere the copy
    /// can see, so any write asks the same. With `forwarder`, every use
    /// must be a read through the parameter, a whole read or a reborrow
    /// passed once as a call's argument. `None` for a release copy with a
    /// loop, a mutable reference parameter (but a forwarder's uncounted
    /// one), a dev build, or, with `forwarder`, a use of another kind.
    ///
    /// cost: one pass over the copy's instructions and their operand
    /// slots, and one over its write effects.
    fn reference_extents(
        &self,
        copy: &Body,
        forwarder: bool,
        outer: Option<(DefId, TyList)>,
    ) -> Option<(u64, u64)> {
        use hd_tir::ir::{Role, Word};
        if self.memo().is_none() || copy.tags.contains(&Tag::Loop) {
            return None;
        }
        // A forwarder makes one call.
        let calls = copy.tags.iter().filter(|t| {
            matches!(
                t,
                Tag::Call
                    | Tag::CallValue
                    | Tag::DefaultCall
                    | Tag::Await
                    | Tag::AwaitValue
                    | Tag::AwaitAll
            )
        });
        if forwarder && calls.count() != 1 {
            return None;
        }
        let refs = self.reference_params(copy, true)?;
        // A forwarder passes a `&mut` parameter on as it passes a shared
        // one: the inner call holds its loan exactly as the outer did.
        let passed = |ty| match self.pool().get(ty) {
            TyData::Ref {
                mutable, counted, ..
            } => !mutable || (forwarder && !counted),
            _ => false,
        };
        if refs.is_empty() || refs.iter().any(|&(_, ty)| !passed(ty)) {
            return None;
        }
        let params = hd_tir::own::params(copy);
        let mut ordinal = vec![None; copy.local_ty.len()];
        for &(k, _) in &refs {
            ordinal[*params.get(k)? as usize] = Some(k);
        }
        let n = copy.len();
        // A forwarder's parameters bound as values ([`Self::forwarded_refs`]).
        let mut moved = 0u64;
        // A forwarder's one call is a direct call, or one through a
        // function value read through a reference parameter, which a
        // caller that knows the referent may make direct, as LLVM's inline
        // cost analysis credits a callee's indirect call that the call
        // site's constant arguments make direct
        // (`CallAnalyzer::visitCallBase`'s indirect call bonus). Besides
        // it, a forwarder only reads through its parameters or passes
        // them on, and gives the call's result: copying it replaces one
        // call with another, LLVM's wrapper case and rustc's MIR inliner
        // on a forwarding shim. Any other work keeps it a call here.
        if forwarder {
            let call = (0..n).find(|&i| matches!(copy.tags[i], Tag::Call | Tag::CallValue))?;
            // A reference parameter that carries a count (`*T`), which
            // the outer call takes owned (no lent bit), passed whole to
            // an inner argument that keeps it, is bound as a value, not
            // named in place: the copy then moves the caller's argument
            // on, as the outer call did. Named in place, the copy would
            // read it as a copy for the inner call and drop the caller's
            // own after it: one retain and one release more. A lent one
            // is named in place, as the outer call's entry takes the
            // same count the copy's read does.
            let param_of = |a: u32| {
                let mut i = Ref(a).as_inst()?.0 as usize;
                while copy.same_value_coercion(i) {
                    i = Ref(copy.data[i][0]).as_inst()?.0 as usize;
                }
                if copy.tags[i] != Tag::Read {
                    return None;
                }
                let view = copy.view(copy.data[i][0]);
                let hd_tir::ir::Root::Local(l) = view.root else {
                    return None;
                };
                (view.steps(copy).next().is_none())
                    .then(|| params.iter().position(|&p| p == l))
                    .flatten()
            };
            // The inner call keeps argument `k` when it takes it as a value
            // or a counted pointer, owned (no lent bit); a borrow (`&T`)
            // keeps nothing.
            let keeps = |k: usize, a: u32| {
                let borrow = Ref(a).as_inst().is_some_and(|v| {
                    matches!(
                        self.pool().get(copy.ty[v.0 as usize]),
                        TyData::Ref { counted: false, .. }
                    )
                });
                !borrow && u32::try_from(k).is_ok_and(|k| !self.lends_argument(copy, call, k))
            };
            // Only forwarding a counted pointer can depend on the outer
            // call's lent mask. Reading it earlier records a dependency
            // even for a rejected copy, invalidating its caller when
            // the summary becomes available on the next build (#3342).
            let lent = OnceCell::new();
            for (k, &a) in hd_tir::inline::arguments(copy, call).iter().enumerate() {
                if let Some((def, args)) = outer
                    && let Some(p) = param_of(a)
                    && p < 64
                    && matches!(
                        self.pool().get(copy.local_ty[params[p] as usize]),
                        TyData::Ref { counted: true, .. }
                    )
                    && *lent.get_or_init(|| self.lends(def, args)) & (1 << p) == 0
                    && keeps(k, a)
                {
                    moved |= 1 << p;
                }
            }
            if copy.tags[call] == Tag::CallValue {
                let callee = Ref(copy.data[call][0]).as_inst()?.0 as usize;
                if copy.tags[callee] != Tag::Read {
                    return None;
                }
                let view = copy.view(copy.data[callee][0]);
                let hd_tir::ir::Root::Local(l) = view.root else {
                    return None;
                };
                if ordinal[l as usize].is_none() || view.steps(copy).next() != Some(Proj::Deref) {
                    return None;
                }
            }
            let root = *copy.sub_root.first()? as usize;
            // It gives the call's result, or ends after a call that gives
            // nothing; a reborrow's loan spans the call alone.
            let tail = copy.data[root][1];
            let gives_call = copy.tags[root] == Tag::Block
                && (Ref(tail).as_inst().map(|v| v.0 as usize) == Some(call)
                    || (tail == hd_tir::ir::NONE && copy.ty[call] == copy.ty[root]));
            // A run-time pointer loan around the call (a receiver through
            // a `*mut` field) comes along: each copy opens and closes its
            // own.
            if !gives_call
                || (0..n).any(|i| {
                    i != call
                        && i != root
                        && !matches!(
                            copy.tags[i],
                            Tag::Read | Tag::Ref | Tag::LoanBegin | Tag::LoanClose
                        )
                })
            {
                return None;
            }
        }
        let root = *copy.sub_root.first()? as usize;
        // Per row, the parameter its value derives from.
        let mut derived: Vec<Option<usize>> = vec![None; n];
        // Per parameter, the last row a derived value is used at, `n`
        // when one flows out, and whether a use ends nowhere visible.
        let mut last = [0usize; 64];
        let mut unknown = 0u64;
        let uses = if forwarder {
            hd_tir::ir::use_counts(copy, 0..n, Word::uses_value, |_| {})
        } else {
            vec![0u32; n]
        };
        for i in 0..n {
            let tag = copy.tags[i];
            // Places rooted at a parameter or a derived value.
            let (a, b) = tag.operands();
            for (x, op) in [a, b].into_iter().enumerate() {
                if op != hd_tir::ir::Op::Place {
                    continue;
                }
                let view = copy.view(copy.data[i][x]);
                let k = match view.root {
                    hd_tir::ir::Root::Local(l) => ordinal[l as usize],
                    hd_tir::ir::Root::Value(v) => {
                        Ref(v).as_inst().and_then(|v| derived[v.0 as usize])
                    }
                    _ => None,
                };
                let Some(k) = k else {
                    continue;
                };
                last[k] = last[k].max(i);
                let whole = view.whole();
                let through = view.steps(copy).next() == Some(Proj::Deref);
                match tag {
                    Tag::Read if whole => {
                        if copy.data[i][1] == hd_tir::ir::ReadMode::Move as u32 {
                            return None;
                        }
                        derived[i] = Some(k);
                    }
                    Tag::Read if through => {}
                    Tag::Ref if !forwarder && !whole => derived[i] = Some(k),
                    // A reborrow through the parameter, `&*p`, passed on.
                    Tag::Ref if forwarder && through => derived[i] = Some(k),
                    _ if forwarder => return None,
                    _ => unknown |= 1 << k,
                }
            }
            // Derived values used as values.
            let mut fail = false;
            hd_tir::ir::slots(copy, i, |_, v, w| {
                if matches!(w, Word::Block | Word::Inst) {
                    return;
                }
                let Some(k) = Ref(v)
                    .as_inst()
                    .and_then(|v| derived.get(v.0 as usize).copied().flatten())
                else {
                    return;
                };
                match w {
                    Word::Value(Role::Arg(_)) if matches!(tag, Tag::Call | Tag::CallValue) => {
                        last[k] = last[k].max(i);
                    }
                    _ if forwarder => fail = true,
                    Word::Value(Role::Tail) if i == root => last[k] = n,
                    Word::Value(Role::Tail) => {
                        last[k] = last[k].max(i);
                        derived[i] = Some(k);
                    }
                    Word::Value(_) if copy.same_value_coercion(i) => {
                        last[k] = last[k].max(i);
                        derived[i] = Some(k);
                    }
                    Word::Value(_) if matches!(tag, Tag::Break | Tag::Return) => {
                        last[k] = n;
                    }
                    // A place root, counted above.
                    Word::Value(Role::Lend) if matches!(tag, Tag::Read | Tag::Ref) => {}
                    _ => unknown |= 1 << k,
                }
            });
            if fail {
                return None;
            }
            // A decision takes the value of the blocks it runs.
            if matches!(tag, Tag::If | Tag::Match | Tag::Scope | Tag::Guard) {
                hd_tir::ir::slots(copy, i, |_, v, w| {
                    if w == Word::Block
                        && let Some(k) = derived.get(v as usize).copied().flatten()
                    {
                        derived[i] = Some(k);
                    }
                });
            }
            if forwarder
                && matches!(copy.tags[i], Tag::Read | Tag::Ref)
                && derived[i].is_some()
                && uses[i] != 1
            {
                return None;
            }
        }
        let may_write = |c: &Callee| self.call_may_write(c);
        let effects = hd_tir::own::WriteEffects::new(copy);
        let written = (0..n)
            .rev()
            .find(|&i| effects.in_range(i..i + 1, &may_write));
        let (mut mask, mut needs) = (0, 0);
        for &(k, _) in refs.iter().filter(|&&(k, _)| moved & (1 << k) == 0) {
            mask |= 1 << k;
            if written.is_some_and(|w| unknown & (1 << k) != 0 || w > last[k]) {
                needs |= 1 << k;
            }
        }
        Some((mask, needs))
    }

    /// The arguments of call `call` in `body` that take no loan (bit k:
    /// argument k): a local place no counted pointer leads to
    /// ([`Self::uncounted_lends`]), or data built once that no write ever
    /// reaches (`crate::static_data`).
    fn loan_free(
        &self,
        body: &Body,
        call: usize,
        statics: &mut crate::static_data::Statics<'_>,
    ) -> u64 {
        let built =
            hd_tir::own::promote::arg_mask(hd_tir::inline::arguments(body, call), |_, arg| {
                statics.built_once(body, hd_tir::ir::PlaceRoot::Value(Ref(arg)))
            });
        self.uncounted_lends(body, call) | built
    }

    /// Promote an independent scalar reader even when another parameter
    /// writes. Private local roots are distinct from other private roots
    /// and from an enclosing reference parameter's external storage. Two
    /// external parameters, or two parts of one local, keep their address.
    fn writer_values(
        &self,
        copy: &Body,
        caller: &Body,
        call: usize,
        mask: u64,
        origins: &[Option<WriterOrigin>],
    ) -> u64 {
        let readonly = hd_tir::own::promote::read_only_params(copy, mask, &|c| self.call_reads(c));
        let mut candidates = 0;
        let mut writable = mask & !readonly;
        for (k, ty) in copy
            .local_ty
            .iter()
            .zip(&copy.local_flags)
            .filter_map(|(&ty, &flags)| (flags & local_flags::PARAM != 0).then_some(ty))
            .take(64)
            .enumerate()
        {
            if matches!(self.pool().get(ty), TyData::Ref { mutable: true, .. }) {
                // An unused mutable argument still has its call loan.
                writable |= 1 << k;
            } else if readonly & (1 << k) != 0
                && self.lent_referent(ty).is_some()
                && !self.counted_referent(ty)
            {
                candidates |= 1 << k;
            }
        }
        independent_writer_values(
            hd_tir::inline::arguments(caller, call),
            candidates,
            writable,
            origins,
        )
    }

    /// The reference parameters of `copy`, the callee of call `call` in
    /// `caller`, that name their argument's place directly
    /// (`hd_tir::inline::place_params`), in a release build.
    fn place_refs(&self, caller: &Body, call: usize, copy: &Body, sites: &[bool]) -> u64 {
        if self.memo().is_none() {
            return 0;
        }
        let local_ref = |t| self.local_reference_type(self.pool().erase_fn_deps(t));
        hd_tir::inline::place_params(caller, call, copy, &local_ref, sites)
    }

    /// The unchanged reference bindings of a scalar void writer. Direct
    /// substitution preserves writes through them without an owning copy.
    fn scalar_writer_refs(&self, copy: &Body) -> Option<u64> {
        if self.memo().is_none()
            || copy
                .sub_root
                .first()
                .is_none_or(|&r| copy.ty[r as usize] != Ty::VOID)
            || !self.plain_memory(copy)
        {
            return None;
        }
        let mut mask = 0;
        for (param, (&ty, &flags)) in copy
            .local_ty
            .iter()
            .zip(&copy.local_flags)
            .filter(|(_, flags)| **flags & local_flags::PARAM != 0)
            .enumerate()
        {
            if self.local_reference_type(ty) {
                if param >= 64 || flags & (local_flags::ASSIGNED | local_flags::CAPTURED) != 0 {
                    return None;
                }
                mask |= 1 << param;
            }
        }
        (mask != 0).then_some(mask)
    }

    /// Whether each reference parameter of `def` at `targs` is a declared
    /// local reference, `&T` or `&mut T`, whatever the body does through it.
    fn only_local_references(&self, copy: &Body) -> bool {
        self.reference_params(copy, true)
            .is_some_and(|refs| refs.iter().all(|&(_, t)| self.local_reference_type(t)))
    }

    /// Whether `t` is a local reference type.
    fn local_reference_type(&self, t: Ty) -> bool {
        matches!(self.pool().get(t), TyData::Ref { counted: false, .. })
    }

    /// Whether a declared parameter of `def` is a local reference.
    fn declares_local_reference(&self, def: DefId) -> bool {
        self.signature(def)
            .is_some_and(|(params, _, _)| params.iter().any(|&t| self.local_reference_type(t)))
    }

    /// The existing cost filter: local references and value-layout types,
    /// no lowered collection intrinsics (`push`), and no continuing calls
    /// except compiler intrinsics. Value-layout aggregates
    /// may still hold counted fields. Counts are placed after copying; a
    /// writer's call site separately proves its storage origin and loan
    /// boundary.
    fn plain_memory(&self, copy: &Body) -> bool {
        self.plain_memory_refs(copy, false)
    }

    // Owning parameter bindings preserve counted-pointer call boundaries;
    // this admission never substitutes a writer's place directly. The
    // result is void or a plain value: no reference and no count, so it
    // cannot carry a borrow of a parameter out of the copy (an iterator's
    // `next(&mut self) -> T?` over plain items). LLVM's inliner prices a
    // pointer-writing callee like any other; the result rule is the one
    // the copy's place substitution needs.
    fn borrowed_writer(&self, copy: &Body) -> bool {
        hd_tir::own::params(copy)
            .iter()
            .any(|&local| self.local_reference_type(copy.local_ty[local as usize]))
            && copy.sub_root.first().is_some_and(|&r| {
                let t = copy.ty[r as usize];
                t == Ty::VOID || (!self.is_open(t) && !self.reference(t) && !self.counted_value(t))
            })
            && self.plain_memory_refs(copy, true)
    }

    fn plain_memory_refs(&self, copy: &Body, counted: bool) -> bool {
        let scalar = |t: Ty| {
            !self.is_open(t)
                && (self.local_reference_type(t)
                    || t == Ty::NEVER
                    || !self.reference(t)
                    || counted && matches!(self.pool().get(t), TyData::Ref { .. }))
        };
        copy.ty.iter().chain(&copy.local_ty).all(|&t| scalar(t))
            && (0..copy.len()).all(|i| {
                let call = matches!(copy.tags[i], Tag::Call | Tag::CallValue | Tag::DefaultCall);
                copy.tags[i] != Tag::Intrinsic
                    && (!call
                        || copy.ty[i] == Ty::NEVER
                        || matches!(
                            hd_tir::inline::known_call(copy, i),
                            Some(Callee::Item { def, .. }) if self.intrinsic(def).is_some()
                        ))
            })
    }

    /// Each root parameter of the already-instantiated copy that is, or
    /// may be in an instance, a reference, as the backend reads it;
    /// `None` when a parameter's type does not settle, except a declared
    /// reference may keep an open referent when it need not be promoted.
    fn reference_params(&self, copy: &Body, open_referents: bool) -> Option<Vec<(usize, Ty)>> {
        let params = hd_tir::own::params(copy);
        let pool = self.pool();
        let mut refs = Vec::new();
        for (k, &local) in params.iter().enumerate() {
            // instantiate already memoized these types; erase only the map.
            let t = pool.erase_fn_deps(copy.local_ty[local as usize]);
            let reference = matches!(pool.get(t), TyData::Ref { .. });
            if t == Ty::POISON || (self.is_open(t) && !(open_referents && reference)) {
                return None;
            }
            if reference || self.reference(t) {
                refs.push((k, t));
            }
        }
        Some(refs)
    }

    /// Whether `copy`, a callee's body at the types of call `c` of
    /// `caller`, takes the call's arguments and gives its result at the
    /// types they have once the caller's opaque results are opened
    /// (`inline_into`): each parameter's `Store` and the root's `Break`
    /// are then well typed. A parameter the call lends by kind takes the
    /// argument's type, as the call binds it. Any other difference keeps
    /// the call.
    /// Whether call `c` of `body` lends its argument `k`: the callee's
    /// instance takes it with no count ([`ProgramEnv::lends`]). An unknown
    /// callee owns it.
    fn lends_argument(&self, body: &Body, c: usize, k: u32) -> bool {
        hd_tir::inline::known_call(body, c)
            .and_then(|callee| match callee {
                Callee::Item { def, targs } => Some((def, targs)),
                Callee::TraitMethod { .. } => self.impl_target(&callee),
            })
            .is_some_and(|(def, targs)| self.lends(def, targs) & (1 << k) != 0)
    }

    fn fits_call(&self, caller: &Body, c: usize, copy: &mut Body) -> bool {
        self.bind_call(caller, c, copy, true)
    }

    fn bind_call(&self, caller: &Body, c: usize, copy: &mut Body, emit: bool) -> bool {
        // Literal closures also reach this gate without callee preparation.
        // Every copied body must complete before cancellation can unwind it.
        if copy.tags.iter().copied().any(crate::whole::is_point) {
            return false;
        }
        let pool = self.pool();
        let open = |t: Ty| hd_mono::reveal(pool, self, t);
        let fits = |got: Option<Ty>, want: Ty| {
            got.is_some_and(|got| got == want || got == Ty::NEVER || want == Ty::NEVER)
        };
        let args = hd_tir::inline::arguments(caller, c);
        // Only a whole forwarding wrapper preserves an existing Memory place.
        if emit
            && self.inline_hint(copy.item) != InlineHint::Always
            && self.memory_value(caller.ty[c]).1
            && !hd_tir::own::returned_param(copy).is_some_and(|n| {
                args.get(usize::from(n)).is_some_and(|&a| {
                    caller.tags.get(a as usize) == Some(&Tag::Read)
                        && caller.local_in_place(caller.data[a as usize][0]).is_some()
                })
            })
        {
            return false;
        }
        let params: Vec<usize> = (0..copy.local_ty.len())
            .filter(|&l| copy.local_flags[l] & hd_tir::ir::local_flags::PARAM != 0)
            .collect();
        let (mut n, mut rebound) = (0, false);
        for (l, &a) in params.into_iter().zip(args) {
            n += 1;
            // A `()` argument has no value; its `Store` stores none.
            if a == hd_tir::ir::NONE {
                continue;
            }
            let Some(arg) = caller.value_ty(a).and_then(open) else {
                return false;
            };
            let want = copy.local_ty[l];
            if matches!(pool.get(want), TyData::Ref { counted: false, .. }) {
                copy.inlined
                    .borrowed
                    .push((LocalId::from_raw(index_word(l)), hd_tir::ir::NONE));
            }
            if lends_by_kind(pool, arg, want) {
                copy.local_ty[l] = arg;
                keep_parameter_kind(pool, copy, l, &|body, call, k| {
                    self.lends_argument(body, call, k)
                });
                rebound = true;
            } else if !fits(Some(arg), want) {
                return false;
            }
        }
        let root = copy.sub_root.first().map(|&r| copy.ty[r as usize]);
        n == args.len()
            && root.is_some_and(|root| fits(open(caller.ty[c]), root))
            && (!rebound || kinds_agree(copy))
    }
}

/// Per local of `body`: the value of its one whole store
/// ([`LocalStores::unique`]), but none for a parameter or a local a `Ref`
/// takes.
pub(crate) fn value_sets(body: &Body) -> Vec<Option<u32>> {
    local_definitions(body, LocalStores::unique)
}

/// Index a local only if its own storage never has its address taken.
pub(crate) fn local_definitions(
    body: &Body,
    definition: impl Fn(&LocalStores, usize) -> Option<u32>,
) -> Vec<Option<u32>> {
    let stores = LocalStores::new(body);
    let mut sets: Vec<_> = (0..body.local_ty.len())
        .map(|l| definition(&stores, l))
        .collect();
    for i in 0..body.len() {
        if body.tags[i] == Tag::Ref
            && let Some(l) = body.local_in_place(body.data[i][0])
        {
            sets[l.idx()] = None;
        }
    }
    for (l, &f) in body.local_flags.iter().enumerate() {
        if f & local_flags::PARAM != 0 {
            sets[l] = None;
        }
    }
    sets
}

/// How many links [`stored_value`] follows; a longer chain of copies
/// stays a call through the value.
const STORED_LINKS: usize = 16;

/// The row that makes the function `CallValue` `i` calls when the body
/// knows it statically, an `ItemRef` or a `Closure`: its callee, or the
/// value of a local stored once with it (`sets`, [`value_sets`]), or of a
/// field, at any depth, of a struct literal such a local holds. A local
/// stored once whole that nothing lends is never written in part, so the
/// field holds the literal's member (store-to-load forwarding, as LLVM's
/// `GVN` forwards a load from an aggregate store).
fn known_value(body: &Body, sets: &[Option<u32>], i: usize) -> Option<u32> {
    if body.tags[i] != Tag::CallValue {
        return None;
    }
    let mut made = body.data[i][0];
    if body.tags.get(made as usize)? == &Tag::Read {
        let place = body.decode_place(body.data[made as usize][0])?;
        let hd_tir::ir::PlaceRoot::Local(l) = place.root else {
            return None;
        };
        made = sets[l.idx()]?;
        for p in place.proj {
            let Proj::Field(k) = p else {
                return None;
            };
            made = stored_value(body, sets, made)?;
            let at = Ref(made).as_inst()?.0 as usize;
            if body.tags[at] != Tag::NewStruct {
                return None;
            }
            made = *body.record(body.data[at][1]).get(k as usize)?;
        }
        made = stored_value(body, sets, made)?;
    }
    matches!(
        body.tags.get(made as usize),
        Some(Tag::ItemRef | Tag::Closure)
    )
    .then_some(made)
}

/// The value `v` stands for through whole reads of locals stored once
/// (`sets`) and same-value coercions, at most [`STORED_LINKS`] links, so
/// each callee costs a constant.
fn stored_value(body: &Body, sets: &[Option<u32>], mut v: u32) -> Option<u32> {
    for _ in 0..STORED_LINKS {
        let i = Ref(v).as_inst()?.0 as usize;
        v = match body.tags[i] {
            Tag::Read if body.local_read(i).is_some() => sets[body.local_read(i)?.idx()]?,
            Tag::Coerce if body.same_value_coercion(i) => body.data[i][0],
            _ => return Some(v),
        };
    }
    None
}

#[cfg(test)]
thread_local! {
    /// Rows [`drop_dead_reads`] visited on this thread, for the counted
    /// tests.
    static DEAD_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Deletes the reads at place words `words` that no instruction uses any
/// more, a devirtualized call's callee (`fold_static`), and then each
/// value only they used, transitively: reads that move nothing,
/// references to places and same-value coercions, and the loans those
/// began. Each goes as `crate::structure_specialize`'s unused records
/// do, into an empty block. The reference is LLVM's dead-code
/// elimination of a load with no use (`isInstructionTriviallyDead`).
///
/// Unlike `crate::dead::run`, it needs no `drops` rule: each read it
/// deletes has a root that `crate::static_data::Statics` resolved, an
/// uncounted reference or a built-once record that lives as long as
/// the program, so deleting a last use moves no drop (#3279). In a
/// debug build `ends_nothing` checks that of each deleted read's root.
///
/// cost: one pass counting each value's uses, then a worklist in which
/// each row enters once.
fn drop_dead_reads(
    body: &mut Body,
    words: &[u32],
    ends_nothing: &mut dyn FnMut(&Body, hd_tir::ir::PlaceRoot) -> bool,
) {
    use hd_tir::ir::{Word, slots};
    let n = body.len();
    #[cfg(test)]
    DEAD_WORK.with(|w| w.set(w.get() + n));
    let mut uses = hd_tir::ir::use_counts(body, 0..n, Word::uses_value, |_| {});
    let words: HashSet<u32> = words.iter().copied().collect();
    let pure = |b: &Body, i: usize| match b.tags[i] {
        Tag::Read => {
            b.data[i][1] != hd_tir::ir::ReadMode::Move as u32
                && b.decode_place(b.data[i][0]).is_some_and(|p| {
                    matches!(
                        p.root,
                        hd_tir::ir::PlaceRoot::Value(_) | hd_tir::ir::PlaceRoot::Local(_)
                    )
                })
        }
        Tag::Ref => true,
        Tag::Coerce => b.same_value_coercion(i),
        _ => false,
    };
    let mut work: Vec<usize> = (0..n)
        .filter(|&i| body.tags[i] == Tag::Read && uses[i] == 0 && words.contains(&body.data[i][0]))
        .collect();
    let mut gone = vec![false; n];
    while let Some(i) = work.pop() {
        #[cfg(test)]
        DEAD_WORK.with(|w| w.set(w.get() + 1));
        if gone[i] || uses[i] != 0 || !pure(body, i) {
            continue;
        }
        debug_assert!(
            body.tags[i] != Tag::Read
                || body
                    .decode_place(body.data[i][0])
                    .is_some_and(|p| ends_nothing(body, p.root)),
            "#3279: a deleted read's root may hold a Drop value whose drop it moves"
        );
        gone[i] = true;
        slots(body, i, |_, v, w| {
            if matches!(w, Word::Value(_))
                && let Some(v) = Ref(v).as_inst()
                && let Some(u) = uses.get_mut(v.0 as usize)
            {
                *u -= 1;
                if *u == 0 {
                    work.push(v.0 as usize);
                }
            }
        });
    }
    for i in 0..n {
        let named = body.data[i][0] as usize;
        if matches!(body.tags[i], Tag::LoanBegin | Tag::LoanClose) && gone.get(named) == Some(&true)
        {
            gone[i] = true;
        }
    }
    if !gone.contains(&true) {
        return;
    }
    let empty = body.push_record(&[]);
    for i in (0..n).filter(|&i| gone[i]) {
        body.tags[i] = Tag::Block;
        body.data[i] = [empty, hd_tir::ir::NONE];
        body.ty[i] = Ty::VOID;
    }
}

/// The type of `copy`'s root, its result.
fn root_type(copy: &Body) -> Option<Ty> {
    copy.sub_root.first().map(|&r| copy.ty[r as usize])
}

/// Reject an oversized candidate before querying its call costs. Failed
/// automatic candidates must not scan an arbitrary root per call site.
fn priced_inline(
    body: &Body,
    limit: usize,
    rows: &dyn RowCost,
    cost: impl FnMut(&Callee) -> usize,
) -> bool {
    priced_by(body, limit, hd_tir::inline::inlinable, rows, cost)
}

/// A size check over a body's lowered price ([`hd_tir::inline::sized`]
/// or [`hd_tir::inline::inlinable`]).
type Fits = fn(&Body, usize, &dyn RowCost) -> bool;

/// [`priced_inline`] with `fits` for the size check: `inlinable`, or
/// `sized` for a callee judged as written before its copy simplifies.
fn priced_by(
    body: &Body,
    limit: usize,
    fits: Fits,
    rows: &dyn RowCost,
    cost: impl FnMut(&Callee) -> usize,
) -> bool {
    if !fits(body, limit, rows) {
        return false;
    }
    let retained = entry_work(body, cost);
    retained <= limit && (retained == 0 || fits(body, limit - retained, rows))
}

/// Non-removable work on the root's straight-line entry prefix. Nested
/// blocks and instructions past a control transfer have an unproved
/// frequency, so keep their ordinary size cost. Each root row is visited
/// once without allocation or recursion; preparation memoizes the result.
fn entry_work(body: &Body, mut cost: impl FnMut(&Callee) -> usize) -> usize {
    let Some(&root) = body.sub_root.first() else {
        return 0;
    };
    let root = root as usize;
    if body.tags[root] != Tag::Block {
        return 0;
    }
    let mut work = 0usize;
    for &row in body.record(body.data[root][0]) {
        let i = row as usize;
        if let Some(callee) = hd_tir::inline::known_call(body, i) {
            work = work.saturating_add(cost(&callee));
        }
        let (a, b) = body.tags[i].operands();
        if body.ty[i] == Ty::NEVER
            || body.tags[i] == Tag::Block
            || [a, b]
                .iter()
                .any(|op| matches!(op, hd_tir::ir::Op::Block | hd_tir::ir::Op::Blocks))
        {
            break;
        }
    }
    work
}

/// Constant-time vector-length checks and at most K string rows, before any
/// candidate clone. Large literals and side tables cannot multiply by sites.
fn copy_metadata_fits(body: &Body) -> bool {
    copy_metadata_fits_with(body, || {})
}

fn copy_metadata_fits_with(body: &Body, visit: impl FnMut()) -> bool {
    bounded_inline_metadata_with(body, visit).is_some()
}

/// Existing copy-metadata budget, exposed for generated traversal hook copies.
/// Vector lengths reject overbudget bodies before reading their elements.
#[must_use]
pub fn bounded_inline_metadata(body: &Body) -> Option<usize> {
    bounded_inline_metadata_with(body, || {})
}

fn bounded_inline_metadata_with(body: &Body, mut visit: impl FnMut()) -> Option<usize> {
    let mut remaining = COPY_METADATA_BUDGET;
    for len in [
        body.len(),
        body.extra.len(),
        body.local_ty.len(),
        body.consts.len(),
        body.sub_root.len(),
        body.cap_local.len(),
        body.label_inst.len(),
        body.fallback.len(),
        body.held_args.len(),
        body.loan_slots.len().saturating_mul(4),
        body.inlined.frames.len(),
        body.inlined.origins.len(),
        body.inlined.shared.len(),
        body.inlined.captures.len().saturating_mul(3),
        body.inlined.borrowed.len().saturating_mul(2),
    ] {
        visit();
        let next = remaining.checked_sub(len)?;
        remaining = next;
    }
    for row in &body.loan_slots {
        visit();
        remaining = remaining.checked_sub(row.path.len())?;
    }
    for text in &body.strings {
        visit();
        let next = remaining.checked_sub(text.len().div_ceil(4).max(1))?;
        remaining = next;
    }
    Some(COPY_METADATA_BUDGET - remaining)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriterOrigin {
    Local(u32),
    Parameter(u32),
}

/// Plain local storage has no dynamic alias loan. An unchanged reference
/// parameter already has the enclosing call's loan. Keep other arguments'
/// call boundaries, including counted-pointer paths and shared variables.
fn writer_origins(body: &Body) -> Vec<Option<WriterOrigin>> {
    writer_origins_counted(body, || {})
}

/// Count each row and each distinct place's projection once. The call-site
/// walk never follows a projection chain anew for each reference to it.
fn writer_origins_counted(body: &Body, mut visit: impl FnMut()) -> Vec<Option<WriterOrigin>> {
    let mut shared = vec![false; body.local_ty.len()];
    for (&local, &mode) in body.cap_local.iter().zip(&body.cap_mode) {
        visit();
        shared[local.idx()] |= mode.shares();
    }
    let mut places = HashMap::default();
    let mut origin = vec![None; body.len()];
    for i in 0..body.len() {
        visit();
        origin[i] = match body.tags[i] {
            Tag::Ref => *places.entry(body.data[i][0]).or_insert_with(|| {
                let place = body.view(body.data[i][0]);
                place
                    .local()
                    .filter(|&local| {
                        !shared[local as usize]
                            && place.steps(body).all(|step| {
                                visit();
                                matches!(step, Proj::Field(_) | Proj::Variant(_))
                            })
                    })
                    .map(WriterOrigin::Local)
            }),
            Tag::Read => body
                .local_read(i)
                .filter(|local| {
                    let flags = body.local_flags[local.idx()];
                    flags & local_flags::PARAM != 0
                        && flags & (local_flags::ASSIGNED | local_flags::CAPTURED) == 0
                })
                .map(|local| WriterOrigin::Parameter(local.raw())),
            Tag::Coerce
                if body.record(body.data[i][1]).first()
                    == Some(&(hd_tir::ir::Coercion::Identity as u32)) =>
            {
                Ref(body.data[i][0])
                    .as_inst()
                    .and_then(|value| origin[value.0 as usize])
            }
            _ => None,
        };
    }
    origin
}

/// One index of the call's at most 64 reference arguments, then one
/// reader walk. No reader rescans the writers or follows a place chain.
fn independent_writer_values(
    args: &[u32],
    candidates: u64,
    writable: u64,
    origins: &[Option<WriterOrigin>],
) -> u64 {
    let origin = |arg: u32| {
        Ref(arg)
            .as_inst()
            .and_then(|i| origins.get(i.0 as usize))
            .copied()
            .flatten()
    };
    let mut locals = HashSet::default();
    let mut external = false;
    for (k, &arg) in args.iter().enumerate().take(64) {
        if writable & (1 << k) == 0 {
            continue;
        }
        match origin(arg) {
            Some(WriterOrigin::Local(local)) => {
                locals.insert(local);
            }
            Some(WriterOrigin::Parameter(_)) => external = true,
            None => return 0,
        }
    }
    hd_tir::own::promote::arg_mask(args, |k, arg| {
        candidates & (1 << k) != 0
            && origin(arg).is_some_and(|source| match source {
                WriterOrigin::Local(local) => !locals.contains(&local),
                WriterOrigin::Parameter(_) => !external,
            })
    })
}

/// Count uses once for the caller, rather than walking it separately for
/// each writer's argument. Cleanup-only uses do not expose an address.
fn writer_uses(body: &Body) -> Vec<u32> {
    writer_uses_counted(body, || {})
}

fn writer_uses_counted(body: &Body, mut visit: impl FnMut()) -> Vec<u32> {
    // One visit per row, and one per slot counted.
    (0..body.len()).for_each(|_| visit());
    let rows = (0..body.len()).filter(|&i| !matches!(body.tags[i], Tag::Drop | Tag::LoanEnd));
    let counted = |w| matches!(w, hd_tir::ir::Word::Value(_) | hd_tir::ir::Word::Provider);
    hd_tir::ir::use_counts(body, rows, counted, |w| {
        if counted(w) {
            visit();
        }
    })
}

/// Only the call reads this evaluated shared address. Replacing it by a
/// scalar read cannot change another use of the same reference value.
fn fresh_writer_args(body: &Body, call: usize, uses: &[u32]) -> u64 {
    hd_tir::own::promote::arg_mask(hd_tir::inline::arguments(body, call), |_, arg| {
        Ref(arg).as_inst().is_some_and(|inst| {
            let i = inst.0 as usize;
            body.tags[i] == Tag::Ref && body.data[i][1] & ref_word::MUT == 0 && uses[i] == 1
        })
    })
}

fn writer_arguments(body: &Body, call: usize, mask: u64, origins: &[Option<WriterOrigin>]) -> bool {
    hd_tir::inline::arguments(body, call)
        .iter()
        .enumerate()
        .take(64)
        .filter(|&(k, _)| mask & (1 << k) != 0)
        .all(|(_, &arg)| {
            let Some(i) = Ref(arg).as_inst().map(|v| v.0 as usize) else {
                return false;
            };
            origins[i].is_some()
        })
}

/// A read of an unchanged reference parameter retains a visible origin
/// after substitution: the ownership walk follows the read back to that
/// parameter. So does its weakening (`&mut T` to `&T`, a `&self` call
/// through a `&mut` parameter), the same address. References held in
/// fields or call results lack this proof.
fn reference_read_args(body: &Body, call: usize) -> u64 {
    hd_tir::own::promote::arg_mask(hd_tir::inline::arguments(body, call), |_, arg| {
        let Some(mut i) = Ref(arg).as_inst().map(|v| v.0 as usize) else {
            return false;
        };
        if body.tags[i] == Tag::Coerce
            && body.record(body.data[i][1]).first() == Some(&(hd_tir::ir::Coercion::Weaken as u32))
        {
            let Some(source) = Ref(body.data[i][0]).as_inst() else {
                return false;
            };
            i = source.0 as usize;
        }
        if body.tags[i] != Tag::Read {
            return false;
        }
        let Some(local) = body.local_read(i) else {
            return false;
        };
        let flags = body.local_flags[local.idx()];
        flags & local_flags::PARAM != 0
            && flags & (local_flags::ASSIGNED | local_flags::CAPTURED) == 0
    })
}

/// Weakening an address of an uncaptured local keeps its evaluated
/// reference. An ordinary inline binding retains that origin; directly
/// substituting the coercion would hide it behind a value-rooted place.
fn weakened_read_args(body: &Body, call: usize) -> u64 {
    if body.tags.iter().copied().any(crate::whole::is_point) {
        return 0;
    }
    hd_tir::own::promote::arg_mask(hd_tir::inline::arguments(body, call), |_, arg| {
        let Some(i) = Ref(arg).as_inst().map(|v| v.0 as usize) else {
            return false;
        };
        body.tags[i] == Tag::Coerce
            && body.record(body.data[i][1]).first() == Some(&(hd_tir::ir::Coercion::Weaken as u32))
            && Ref(body.data[i][0]).as_inst().is_some_and(|source| {
                hd_tir::own::promote::promotable_ref(body, source.0 as usize, i)
            })
    })
}

/// A single-use shared reference into an immutable value capture may
/// read that capture once instead. It is the closure's own snapshot,
/// rather than a cell another invocation can change.
fn captured_read_args(body: &Body, call: usize) -> u64 {
    if body.tags.iter().copied().any(crate::whole::is_point) {
        return 0;
    }
    hd_tir::own::promote::arg_mask(hd_tir::inline::arguments(body, call), |_, arg| {
        let Some(i) = Ref(arg).as_inst().map(|v| v.0 as usize) else {
            return false;
        };
        if body.tags[i] != Tag::Ref || body.data[i][1] & ref_word::MUT != 0 {
            return false;
        }
        let p = body.view(body.data[i][0]);
        let Some(local) = p.local().filter(|_| p.steps(body).next().is_none()) else {
            return false;
        };
        let mut captured = false;
        for (&l, &mode) in body.cap_local.iter().zip(&body.cap_mode) {
            if l.raw() == local {
                if mode.shares() {
                    return false;
                }
                captured = true;
            }
        }
        if !captured {
            return false;
        }
        let mut ops = Vec::new();
        let mut seen = 0;
        for j in 0..body.len() {
            hd_tir::own::operands(body, j, &mut ops);
            let n = ops.iter().filter(|o| o.value == arg).count();
            if j == call {
                seen += n;
            } else if n != 0 && !matches!(body.tags[j], Tag::Drop | Tag::LoanEnd) {
                return false;
            }
        }
        seen == 1
    })
}

/// Carries a rebound parameter's reference kind through copies already
/// inlined into `copy`. Bottom-up inlining may have bound a nested
/// `&mut self` to a read of the outer parameter before this caller made
/// that parameter counted. Its whole reads and the binding locals they
/// fill must follow the argument's kind too; otherwise ownership sees a
/// `&mut T` read of a `*mut T` local and inserts a page-table count.
///
/// The kind follows a read only into a destination that lends it: a
/// place's root, an argument the callee's instance is lent (`lent`, per
/// call and argument), or a binding local, whose own reads follow the
/// same rule. A destination that holds the read keeps the declared kind:
/// a field, element or payload of a new value, an argument the callee
/// owns, a store into any other place, a block's value and so a return
/// value. That destination's type is a local reference, which its drop
/// releases as one, so the read takes the page-table count that release
/// matches; at the argument's kind it would take an object count no drop
/// gives back. A copy has no closure (`hd_tir::inline`), so nothing
/// captures it.
fn keep_parameter_kind(
    pool: &InternPool,
    copy: &mut Body,
    param: usize,
    lent: &dyn Fn(&Body, usize, u32) -> bool,
) {
    let mut stores = vec![0u32; copy.local_ty.len()];
    for (data, &tag) in copy.data.iter().zip(&copy.tags) {
        let word = data[0];
        if tag == Tag::Store && word & place::BARE_LOCAL != 0 {
            stores[(word & !place::BARE_LOCAL) as usize] += 1;
        }
    }
    let binding = |i: usize| {
        let word = copy.data[i][0];
        copy.tags[i] == Tag::Store
            && word & place::BARE_LOCAL != 0
            && stores[(word & !place::BARE_LOCAL) as usize] == 1
    };
    let mut held = vec![false; copy.len()];
    let mut operands = Vec::new();
    for i in 0..copy.len() {
        hd_tir::own::operands(copy, i, &mut operands);
        for o in &operands {
            let lends = match o.role {
                hd_tir::ir::Role::Lend | hd_tir::ir::Role::Dropped => true,
                hd_tir::ir::Role::Arg(k) => copy.tags[i].is_call() && lent(copy, i, k),
                hd_tir::ir::Role::Consume => binding(i),
                hd_tir::ir::Role::Tail => false,
            };
            if !lends && let Some(slot) = held.get_mut(o.value as usize) {
                *slot = true;
            }
        }
    }
    let mut locals = vec![false; copy.local_ty.len()];
    locals[param] = true;
    let mut values = vec![false; copy.len()];
    for i in 0..copy.len() {
        if let Some(local) = copy.local_read(i)
            && locals[local.idx()]
            && !held[i]
        {
            let kind = copy.local_ty[local.idx()];
            if copy.ty[i] == kind || lends_by_kind(pool, kind, copy.ty[i]) {
                copy.ty[i] = kind;
                values[i] = true;
            }
        }
        if copy.tags[i] == Tag::Store {
            let [word, value] = copy.data[i];
            let local =
                (word & place::BARE_LOCAL != 0).then_some((word & !place::BARE_LOCAL) as usize);
            let source = Ref(value).as_inst().map(|v| v.0 as usize);
            if let (Some(local), Some(source)) = (local, source)
                && values.get(source) == Some(&true)
                && stores[local] == 1
            {
                let kind = copy.ty[source];
                if copy.local_ty[local] == kind || lends_by_kind(pool, kind, copy.local_ty[local]) {
                    copy.local_ty[local] = kind;
                    locals[local] = true;
                }
            }
        }
    }
}

/// Whether each value a block of `copy` takes, as its tail or by a
/// `Break`, still has the block's type once parameters took their
/// arguments' kinds: a getter returning `self` would give the counted
/// reference where its result is the local one.
fn kinds_agree(copy: &Body) -> bool {
    let has = |v: u32, want: Ty| {
        Ref(v).as_inst().is_none_or(|v| {
            let t = copy.ty[v.0 as usize];
            t == want || t == Ty::NEVER
        })
    };
    (0..copy.len()).all(|i| {
        let [a, v] = copy.data[i];
        match copy.tags[i] {
            Tag::Block => v == hd_tir::ir::NONE || has(v, copy.ty[i]),
            Tag::Break => copy.label_inst.get(a as usize).is_none_or(|&t| {
                t as usize >= copy.len() || v == hd_tir::ir::NONE || has(v, copy.ty[t as usize])
            }),
            _ => true,
        }
    })
}

/// The root result and explicit returns of the instantiated root sub-body.
fn result_holds_local(pool: &InternPool, copy: &Body) -> bool {
    let root = *copy.sub_root.first().unwrap_or(&hd_tir::ir::NONE) as usize;
    let Some(&ty) = copy.ty.get(root) else {
        return false;
    };
    if ty != Ty::NEVER {
        return holds_local(pool, ty);
    }
    // Explicit returns have a never root. Their operand types have
    // already passed through instantiate's shared substitution memo.
    let topo = hd_tir::ir::Topology::new(copy);
    let results = copy.tags.iter().enumerate().filter_map(|(i, &tag)| {
        if tag != Tag::Return || topo.sub[i] != 0 {
            return None;
        }
        let r = copy.data[i][0];
        copy.value_ty(r)
    });
    holds_local_with(pool, results, || {})
}
/// Whether a value of type `t` holds a local reference (`&T`), outside
/// function types.
fn holds_local(pool: &InternPool, t: Ty) -> bool {
    holds_local_with(pool, [t], || {})
}

fn holds_local_with(
    pool: &InternPool,
    roots: impl IntoIterator<Item = Ty>,
    mut visit: impl FnMut(),
) -> bool {
    let types = pool.types();
    let mut work = Vec::new();
    let mut seen = HashSet::default();
    // Cached metadata skips reference-free results without allocating.
    // Mark when enqueuing: shared parts occupy the worklist only once.
    let mut enqueue = |t, work: &mut Vec<Ty>, seen: &mut HashSet<Ty>| {
        visit();
        if types.has_ref(t) && seen.insert(t) {
            work.push(t);
        }
    };
    for t in roots {
        enqueue(t, &mut work, &mut seen);
    }
    while let Some(t) = work.pop() {
        // The same held-reference forms as Types::ref_slots, with an
        // existential answer. Function signatures are not held values.
        let (elems, tail) = match pool.get(t) {
            TyData::Ref { counted: false, .. } | TyData::Opaque { borrows: true, .. } => {
                return true;
            }
            TyData::Ref { inner, .. } => (TyList::EMPTY, Some(inner)),
            TyData::Adt(_, args) | TyData::TraitValue { args, .. } => (args, None),

            _ => continue,
        };
        for &child in pool.list_items(elems) {
            enqueue(child, &mut work, &mut seen);
        }
        if let Some(tail) = tail {
            enqueue(tail, &mut work, &mut seen);
        }
    }
    false
}

/// Whether argument type `arg` differs from parameter type `want` only by
/// reference kinds: a counted argument lends itself to a local reference
/// parameter (`ref.convert.lend`), so a copy's parameter local takes the
/// argument's kind.
pub(crate) fn lends_by_kind(pool: &InternPool, arg: Ty, want: Ty) -> bool {
    let types = pool.types();
    arg != want && types.erase_ref_kinds(arg) == types.erase_ref_kinds(want)
}

/// Visits the call graph from `root` bottom-up with an iterative Tarjan
/// walk, so a deep call chain cannot overflow the stack: `scc` gets each
/// strongly connected component once every component its members call
/// has had its turn, with whether it is recursive (two members, or one
/// that calls itself). `done` marks the nodes an earlier walk finished,
/// which this one skips; `callees` gives a node's edges, once per node.
pub fn bottom_up<N: Copy + Eq + std::hash::Hash>(
    root: N,
    done: &dyn Fn(N) -> bool,
    callees: &mut dyn FnMut(N) -> Vec<N>,
    scc: &mut dyn FnMut(&mut Vec<N>, bool),
) {
    hd_base::scc::Online::default().visit(root, |event| {
        match event {
            hd_base::scc::Event::Enter(n, out) => {
                if done(n) {
                    return false;
                }
                out.extend(callees(n));
            }
            hd_base::scc::Event::Component(members, recursive) => {
                scc(&mut members.to_vec(), recursive);
            }
            hd_base::scc::Event::Edge(_, _) | hd_base::scc::Event::Finish(_) => {}
        }
        true
    });
}

/// `i`, a body position or a count of flags, as a `u32` word.
fn index_word(i: usize) -> u32 {
    // ruled out: TIR positions are u32 words, and a solve's flags are
    // instances, whose ids are u32 words too.
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use hd_base::SliceSort as _;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// One unit per row, the price these tests' size checks assume.
    struct EachRow;

    impl hd_tir::inline::RowCost for EachRow {
        fn row(&self, _: &Body, _: usize, _: bool) -> usize {
            1
        }
    }

    use hd_base::DefId;
    use hd_tir::ir::{Body, BodyKind, ReadMode, Tag, local_flags, place};
    use hd_types::{InternPool, Ty, TyData};

    use super::{bottom_up, keep_parameter_kind};

    #[test]
    fn entry_work_handles_empty_and_nonblock_roots() {
        let mut body = Body::new(DefId::from_raw(1), BodyKind::Fn);
        assert_eq!(super::entry_work(&body, |_| panic!("no calls")), 0);
        body.tags = vec![Tag::Return];
        body.sub_root = vec![0];
        assert_eq!(super::entry_work(&body, |_| panic!("no calls")), 0);
    }

    #[test]
    fn lent_initializer_edges_are_bounded_by_arguments_per_round() {
        use hd_tir::ir::{Callee, FieldStores, Place, Providers, TirBuilder, ref_word};
        let pool = InternPool::new();
        let pair = pool.product(pool.list(&[Ty::I32, Ty::I32]), None);
        let reference = pool.reference(pair, true, false);
        let at = hd_base::NodeIdx::NONE;
        let item = |id| Callee::Item {
            def: DefId::from_raw(id),
            targs: hd_types::TyList::EMPTY,
        };
        for (width, depth) in [(32, 0), (1000, 20), (8192, 20)] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            let mut scopes = Vec::new();
            for _ in 0..depth {
                scopes.push((b.open_scope(), b.open_block()));
            }
            let mut calls = Vec::new();
            for _ in 0..width {
                let local = b.local(pair, hd_base::Symbol::NONE, 0, at);
                let init = b.call(&item(2), &[], Providers::None, pair, at);
                b.set(local, init, at);
                let slot = b.place(&Place::local(local));
                let lend = b.emit(Tag::Ref, slot, ref_word::MUT, reference, at);
                let call = b.call(&item(3), &[lend], Providers::None, Ty::VOID, at);
                calls.push((call.0 as usize, init.0 as usize));
            }
            while let Some((scope, block)) = scopes.pop() {
                let block = b.close_block(block, None, Ty::VOID, at);
                b.close_scope(scope, block, Ty::VOID, at);
            }
            let root = b.close_block(root, None, Ty::VOID, at);
            let body = b
                .finish(root, &[])
                .expect("ruled out: every slot is initialized before use");
            let mut visits = 0;
            for _ in 0..super::MAX_ROUNDS {
                let index = FieldStores::for_lends(&body);
                for &(call, init) in &calls {
                    let mut edges =
                        super::lent_producers(&body, call, &index).inspect(|_| visits += 1);
                    assert_eq!(edges.next(), Some(init));
                    assert_eq!(edges.next(), None);
                }
            }
            assert_eq!(visits, width * super::MAX_ROUNDS);
        }
    }

    #[test]
    fn writer_cleanup_does_not_expose_addresses_and_constants_have_no_origin() {
        use hd_tir::ir::{Callee, Providers, Ref, TirBuilder};
        let at = hd_base::NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let value = b.const_value(Ty::I32, 7);
        let arg = b.prim(hd_tir::ir::PrimOp::Add as u32, &[value, value], Ty::I32, at);
        let call = b.call(
            &Callee::Item {
                def: DefId::from_raw(2),
                targs: hd_types::TyList::EMPTY,
            },
            &[arg, value],
            Providers::None,
            Ty::VOID,
            at,
        );
        let root = b.close_block(root, None, Ty::VOID, at);
        let mut body = b.finish(root, &[]).expect("writer arguments");
        let origins = vec![Some(super::WriterOrigin::Local(0)); body.len()];
        let call = call.as_inst().unwrap().0 as usize;
        assert!(super::writer_arguments(&body, call, 1, &origins));
        assert!(!super::writer_arguments(&body, call, 2, &origins));
        let before = super::writer_uses(&body);
        // Cleanup is not an observable read, even when the place's root is
        // an evaluated value whose ordinary uses the analysis counts.
        let place = body.push_record(&[place::ROOT_VALUE, arg.0]);
        body.tags.extend([Tag::Drop, Tag::LoanEnd]);
        body.data.extend([[place, 0]; 2]);
        body.ty.extend([Ty::VOID; 2]);
        let after = super::writer_uses(&body);
        assert_eq!(&after[..before.len()], before);
        assert_eq!(Ref(arg.0).as_inst().map(|i| after[i.0 as usize]), Some(1));
    }

    #[test]
    fn entry_call_work_is_linear_and_does_not_enter_nested_blocks() {
        use hd_tir::ir::{Callee, Providers, TirBuilder};
        let at = hd_base::NodeIdx::NONE;
        let callee = Callee::Item {
            def: DefId::from_raw(2),
            targs: hd_types::TyList::EMPTY,
        };
        for width in [1000, 10_000] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            for _ in 0..width {
                b.call(&callee, &[], Providers::None, Ty::VOID, at);
            }
            let root = b.close_block(root, None, Ty::VOID, at);
            let body = b.finish(root, &[]).expect("straight-line calls");
            let mut visits = 0;
            assert_eq!(
                super::entry_work(&body, |_| {
                    visits += 1;
                    2
                }),
                2 * width
            );
            assert_eq!(visits, width);
            assert_eq!(super::entry_work(&body, |_| 3), 3 * width);
            let mut prices = 0;
            assert!(!super::priced_inline(
                &body,
                super::LOCALLY_HOT_THRESHOLD,
                &EachRow,
                |_| {
                    prices += 1;
                    2
                }
            ));
            assert_eq!(prices, 0, "reject large bodies before target queries");
        }
        for depth in [1, 20] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            let nested: Vec<_> = (0..depth).map(|_| b.open_block()).collect();
            b.call(&callee, &[], Providers::None, Ty::VOID, at);
            for mark in nested.into_iter().rev() {
                b.close_block(mark, None, Ty::VOID, at);
            }
            // A call after a child block is also outside the proven prefix.
            b.call(&callee, &[], Providers::None, Ty::VOID, at);
            let root = b.close_block(root, None, Ty::VOID, at);
            let body = b.finish(root, &[]).expect("nested calls");
            let mut visits = 0;
            assert_eq!(
                super::entry_work(&body, |_| {
                    visits += 1;
                    2
                }),
                0
            );
            assert_eq!(visits, 0);
        }
    }

    #[test]
    fn recursive_copy_publication_precedes_the_completed_cache() {
        let memo = super::Memo::default();
        let key = (DefId::from_raw(1), hd_types::TyList(0));
        assert!(memo.cached_copy(key).is_continue());
        let published = std::sync::Barrier::new(2);
        let finish = std::sync::Barrier::new(2);
        let observed = std::thread::scope(|scope| {
            // cost: one publisher and two barrier rendezvous over one fixed key.
            scope.spawn(|| {
                super::lock(&memo.recursive).insert(key);
                published.wait();
                finish.wait();
                super::lock(&memo.inlined).insert(key, None);
            });
            published.wait();
            let unfinished = !super::lock(&memo.inlined).contains_key(&key);
            let kept = matches!(memo.cached_copy(key), std::ops::ControlFlow::Break(None));
            finish.wait();
            (unfinished, kept)
        });
        // Assert after releasing the publisher, so a failing test cannot
        // leave it waiting at the second barrier during scope cleanup.
        assert_eq!(observed, (true, true));
        assert!(matches!(
            memo.cached_copy(key),
            std::ops::ControlFlow::Break(None)
        ));
        // A copy completed before the cycle was published still takes the
        // normal cached-copy path, whose caller checks active ancestors.
        let body = Body::new(key.0, BodyKind::Fn);
        super::lock(&memo.inlined).insert(
            key,
            Some(super::readers::Candidate::Ready(std::sync::Arc::new((
                body,
                hd_base::Hash128(7),
            )))),
        );
        assert_eq!(
            memo.cached_copy(key).break_value().flatten().unwrap().1,
            hd_base::Hash128(7)
        );
    }

    #[test]
    fn active_copy_index_preserves_wildcards_polymorphic_limits_and_pop() {
        let def = hd_base::DefId::from_raw;
        let root = super::Stack::new((def(1), None), false, super::InlineHint::Default);
        assert_eq!(root.exact(def(1), hd_types::TyList(99)), Some(0));
        root.push(
            (def(2), Some(hd_types::TyList(1))),
            super::InlineHint::Default,
        );
        assert_eq!(root.exact(def(2), hd_types::TyList(1)), Some(1));
        assert_eq!(root.cycle(def(2), hd_types::TyList(2), false), None);
        for i in 0..u32::from(hd_mono::layout::MAX_DEPTH) {
            root.push(
                (def(3), Some(hd_types::TyList(i))),
                super::InlineHint::Default,
            );
        }
        assert_eq!(
            root.cycle(def(3), hd_types::TyList(u32::MAX), false),
            Some(2)
        );
        assert_eq!(
            root.members(2).len(),
            usize::from(hd_mono::layout::MAX_DEPTH)
        );
        for _ in 0..hd_mono::layout::MAX_DEPTH {
            root.pop();
        }
        assert_eq!(root.cycle(def(3), hd_types::TyList(0), false), None);
        root.pop();
        root.push(
            (def(2), Some(hd_types::TyList(2))),
            super::InlineHint::Default,
        );
        assert_eq!(root.exact(def(2), hd_types::TyList(1)), None);
        assert_eq!(root.exact(def(2), hd_types::TyList(2)), Some(1));
        root.pop();
        root.pop();
        root.pop();
        assert!(root.members(0).is_empty());
    }

    #[test]
    fn pathological_active_copy_queries_do_not_walk_chain_depth() {
        let mut counts = Vec::new();
        for depth in [1000u32, 10000] {
            let stack = super::Stack::new(
                (DefId::from_raw(0), None),
                false,
                super::InlineHint::Default,
            );
            for i in 1..=depth {
                stack.push(
                    (DefId::from_raw(i), Some(hd_types::TyList(0))),
                    super::InlineHint::Default,
                );
            }
            for i in 1..=depth {
                assert_eq!(
                    stack.cycle(DefId::from_raw(i), hd_types::TyList(0), false),
                    Some(i as usize)
                );
            }
            counts.push(stack.work.get().ancestor_queries);
            assert_eq!(stack.work.get().ancestor_queries, depth as usize);
        }
        assert_eq!(counts[1], 10 * counts[0]);
    }

    #[test]
    fn pathological_cycle_back_edges_mark_each_active_frame_once() {
        use super::{InlineHint, Stack};
        for depth in [1000u32, 10000] {
            let stack = Stack::new((DefId::from_raw(0), None), false, InlineHint::Default);
            for i in 1..=depth {
                stack.push(
                    (DefId::from_raw(i), Some(hd_types::TyList(0))),
                    InlineHint::Default,
                );
            }
            let mut marked = 0;
            for _ in 0..1000 {
                stack.mark_cycle(0, |_| marked += 1);
            }
            assert_eq!(marked, depth as usize + 1);
        }
        let stack = Stack::new((DefId::from_raw(0), None), false, InlineHint::Default);
        let frame = |i| (DefId::from_raw(i), Some(hd_types::TyList(0)));
        stack.push(frame(1), InlineHint::Always);
        stack.push(frame(2), InlineHint::Always);
        let mut marked = Vec::new();
        stack.mark_cycle(1, |f| marked.push(f.0));
        assert_eq!(marked, [DefId::from_raw(2), DefId::from_raw(1)]);
        stack.mark_cycle(0, |f| marked.push(f.0));
        assert_eq!(marked.len(), 3);
        stack.pop();
        stack.push(frame(2), InlineHint::Always);
        stack.mark_cycle(1, |f| marked.push(f.0));
        assert_eq!(marked.len(), 4);
        stack.push(frame(3), InlineHint::Default);
        stack.push(frame(4), InlineHint::Always);
        stack.mark_cycle(1, |f| marked.push(f.0));
        assert_eq!(marked.last(), Some(&DefId::from_raw(3)));
        stack.mark_cycle(4, |f| marked.push(f.0));
        assert_eq!(marked.last(), Some(&DefId::from_raw(4)));
    }

    #[test]
    fn provider_metadata_width_and_depth_reject_in_constant_work() {
        use hd_base::DefId;
        use hd_tir::ir::{Body, BodyKind, Tag};
        use hd_types::Ty;
        let mut previous = None;
        for (width, depth) in [(1000, 20), (10000, 20), (1000, 200)] {
            let mut body = Body::new(DefId::from_raw(1), BodyKind::Fn);
            for _ in 0..depth {
                let at = super::index_word(body.extra.len());
                body.extra.push(super::index_word(2 * width));
                for _ in 0..width {
                    body.extra.extend([Ty::I32.0, 0]);
                }
                body.tags.push(Tag::With);
                body.data.push([at, 0]);
                body.ty.push(Ty::VOID);
            }
            let mut work = 0;
            assert!(!super::copy_metadata_fits_with(&body, || work += 1));
            assert!(work <= 14);
            if let Some(old) = previous {
                assert_eq!(work, old);
            }
            previous = Some(work);
        }
    }

    #[test]
    fn consumer_capture_origin_budget_rejects_before_scanning_rows() {
        use hd_base::{DefId, NodeIdx, SubId, Symbol};
        use hd_tir::ir::{BodyKind, TirBuilder};
        use hd_types::Ty;
        for width in [350, 3_500] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = builder.open_block();
            let creator = builder.local(Ty::VOID, Symbol::from_raw(0), 0, NodeIdx::NONE);
            let snapshots: Vec<_> = (0..width)
                .map(|_| builder.local(Ty::VOID, Symbol::from_raw(0), 0, NodeIdx::NONE))
                .collect();
            let root = builder.close_block(block, None, Ty::VOID, NodeIdx::NONE);
            let mut body = builder
                .finish(root, &[])
                .expect("generated capture origins");
            body.inlined.captures = snapshots
                .into_iter()
                .map(|snapshot| (SubId::from_raw(0), snapshot, creator))
                .collect();
            let mut visits = 0;
            assert!(!super::copy_metadata_fits_with(&body, || visits += 1));
            assert!(
                visits <= 14,
                "vector lengths reject without walking metadata"
            );
        }
    }

    #[test]
    fn scalar_writer_values_require_independent_storage() {
        use super::WriterOrigin::{Local, Parameter};
        let origins = [
            Some(Local(0)),
            Some(Local(1)),
            Some(Parameter(2)),
            Some(Parameter(3)),
            None,
        ];
        for (args, expected) in [
            ([0, 1], 1), // Different private locals.
            ([0, 0], 0), // Two parts of one local may overlap.
            ([0, 2], 1), // An external parameter cannot point at a private local.
            ([2, 0], 1),
            ([2, 3], 0), // Different parameters may point at the same storage.
            ([0, 4], 0), // Unknown writer origin keeps every reader's address.
        ] {
            assert_eq!(
                super::independent_writer_values(&args, 1, 2, &origins),
                expected
            );
        }
    }

    /// Width does not multiply projection depth: references to one place
    /// share its classification, including across identity SSA chains.
    #[test]
    fn scalar_writer_origins_share_deep_places_in_bounded_rounds() {
        for (width, depth) in [(1000usize, 20usize), (10000, 20), (20, 1000)] {
            let pool = InternPool::new();
            let mut nested = Ty::I32;
            for _ in 0..depth {
                nested = pool.product(pool.list(&[nested]), None);
            }
            let reference = pool.intern_ty(&TyData::Ref {
                inner: Ty::I32,
                mutable: true,
                counted: false,
            });
            let mut body = Body::new(DefId::from_raw(1), BodyKind::Fn);
            body.local_ty = vec![nested];
            body.local_flags = vec![0];
            let mut words = vec![place::ROOT_LOCAL, 0];
            words.extend(std::iter::repeat_n(place::PROJ_FIELD, depth));
            body.extra.push(super::index_word(words.len()));
            body.extra.extend(words);
            let identity = body.push_record(&[hd_tir::ir::Coercion::Identity as u32]);
            for i in 0..width {
                body.tags.push(Tag::Ref);
                body.data.push([0, hd_tir::ir::ref_word::MUT]);
                body.ty.push(reference);
                body.tags.push(Tag::Coerce);
                body.data.push([super::index_word(i * 2), identity]);
                body.ty.push(reference);
            }
            let mut visits = 0;
            for _ in 0..super::MAX_ROUNDS {
                let origins = super::writer_origins_counted(&body, || visits += 1);
                let uses = super::writer_uses_counted(&body, || visits += 1);
                assert_eq!(uses.iter().sum::<u32>(), super::index_word(width));
                assert!(
                    origins
                        .iter()
                        .all(|&private| private == Some(super::WriterOrigin::Local(0)))
                );
            }
            assert_eq!(visits, super::MAX_ROUNDS * (width * 5 + depth));
        }
    }

    /// A counted parameter flows through the unique binding local of an
    /// already-inlined method. A local with another write stays local:
    /// changing it would make that unrelated write ill typed, and the read
    /// it holds keeps the local kind its drop releases.
    #[test]
    fn parameter_kind_follows_only_unique_binding_stores() {
        let pool = InternPool::new();
        let local = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: true,
            counted: false,
        });
        let counted = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: true,
            counted: true,
        });
        let mut body = Body::new(DefId::from_raw(1), BodyKind::Fn);
        body.local_ty = vec![counted, local, local, local];
        body.local_flags = vec![local_flags::PARAM, 0, 0, 0];
        body.tags = vec![
            Tag::Read,
            Tag::Store,
            Tag::Read,
            Tag::Store,
            Tag::Read,
            Tag::Store,
        ];
        body.data = vec![
            [place::BARE_LOCAL, ReadMode::Use as u32],
            [place::BARE_LOCAL | 1, 0],
            [place::BARE_LOCAL, ReadMode::Use as u32],
            [place::BARE_LOCAL | 2, 2],
            [place::BARE_LOCAL | 3, ReadMode::Use as u32],
            [place::BARE_LOCAL | 2, 4],
        ];
        body.ty = vec![local, Ty::VOID, local, Ty::VOID, local, Ty::VOID];

        keep_parameter_kind(&pool, &mut body, 0, &|_, _, _| false);

        assert_eq!(body.ty[0], counted);
        assert_eq!(body.local_ty[1], counted);
        assert_eq!(body.local_ty[2], local, "two writes keep the declared kind");
        assert_eq!(
            body.ty[2], local,
            "a read the other local holds keeps it too"
        );
        assert_eq!(body.ty[4], local, "the unrelated read stays local");
    }

    /// Walks `edges` from each of `roots` in turn, as collection demands
    /// bodies, and gives each node a summary that reads its callees'
    /// outside its component, as the release passes will: per node, the
    /// summary and its component's sorted members and recursion flag.
    fn walk(edges: &[(u32, u32)], roots: &[u32]) -> BTreeMap<u32, (u64, Vec<u32>, bool)> {
        let out = RefCell::new(BTreeMap::<u32, (u64, Vec<u32>, bool)>::new());
        let callees =
            |n: u32| -> Vec<u32> { edges.iter().filter(|e| e.0 == n).map(|e| e.1).collect() };
        for &root in roots {
            let done = |n: u32| out.borrow().contains_key(&n);
            let mut scc = |members: &mut Vec<u32>, recursive: bool| {
                members.sort_stable();
                let mut out = out.borrow_mut();
                for &m in members.iter() {
                    let mut s = u64::from(m) + 1;
                    for c in callees(m).into_iter().filter(|c| !members.contains(c)) {
                        // Callees first: every outside callee is summarized.
                        s = s * 31 + out.get(&c).expect("callee first").0;
                    }
                    out.insert(m, (s, members.clone(), recursive));
                }
            };
            bottom_up(root, &done, &mut |n| callees(n), &mut scc);
        }
        out.into_inner()
    }

    /// The summaries do not depend on the order collection demands bodies
    /// in: a cycle, a self call, shared callees and an unreached node, from
    /// roots in three orders.
    #[test]
    fn summaries_do_not_depend_on_the_order_of_the_roots() {
        let edges = [
            (0, 1),
            (1, 2),
            (2, 1),
            (2, 3),
            (3, 3),
            (4, 0),
            (4, 3),
            (5, 2),
        ];
        let first = walk(&edges, &[0, 4, 5]);
        assert_eq!(first[&1].1, vec![1, 2]);
        assert!(first[&3].2 && !first[&0].2, "{first:?}");
        assert!(!first.contains_key(&6));
        for roots in [&[5, 4, 0][..], &[3, 5, 1, 4, 0], &[2, 0, 5, 4]] {
            assert_eq!(first, walk(&edges, roots), "roots {roots:?}");
        }
    }

    /// Nested recursion groups keep active ancestors while completed child
    /// groups leave the stack. A callback may reorder or consume its list.
    #[test]
    fn component_boundaries_keep_active_ancestors() {
        let edges = [
            vec![1, 4, 6, 7],
            vec![2],
            vec![1, 3],
            vec![3],
            vec![5, 1],
            vec![0],
            vec![],
        ];
        let completed = RefCell::new(hd_base::HashSet::from_iter([7]));
        let mut reads = vec![0; edges.len()];
        let mut components = Vec::new();
        bottom_up(
            0,
            &|n| completed.borrow().contains(&n),
            &mut |n| {
                reads[n] += 1;
                edges[n].clone()
            },
            &mut |members, recursive| {
                completed.borrow_mut().extend(members.iter().copied());
                components.push((members.clone(), recursive));
                members.clear();
            },
        );
        assert_eq!(
            components,
            vec![
                (vec![3], true),
                (vec![1, 2], true),
                (vec![6], false),
                (vec![0, 4, 5], true),
            ]
        );
        assert_eq!(reads, vec![1; edges.len()]);
    }

    /// Width counts members of a recursion group; depth counts groups
    /// nested through outgoing calls. Each body/edge is discovered once,
    /// and each group is completed once, even with duplicate/skipped edges.
    #[test]
    fn component_work_is_linear_at_width_1000_depth_20() {
        for (width, depth) in [(1usize, 1usize), (1000, 1), (1, 20), (1000, 20)] {
            let size = width * depth;
            let edges: Vec<Vec<usize>> = (0..size)
                .map(|n| {
                    let level = n / width;
                    let next = level * width + (n + 1) % width;
                    let mut edges = vec![next, next, size];
                    if level + 1 < depth {
                        edges.push(n + width);
                    }
                    edges
                })
                .collect();
            let completed = RefCell::new(vec![false; size]);
            let mut reads = vec![0; size];
            let mut edge_reads = 0;
            let mut member_visits = 0;
            let mut components = 0;
            bottom_up(
                0,
                &|n| n == size || completed.borrow()[n],
                &mut |n| {
                    reads[n] += 1;
                    edge_reads += edges[n].len();
                    edges[n].clone()
                },
                &mut |members, recursive| {
                    assert!(recursive);
                    assert_eq!(members.len(), width);
                    let level = depth - 1 - components;
                    let mut completed = completed.borrow_mut();
                    for &n in members.iter() {
                        assert_eq!(n / width, level);
                        assert!(!completed[n]);
                        completed[n] = true;
                        member_visits += 1;
                    }
                    components += 1;
                },
            );
            assert_eq!(reads, vec![1; size]);
            assert_eq!(edge_reads, 3 * size + width * (depth - 1));
            assert_eq!(member_visits, size);
            assert_eq!(components, depth);
        }
    }

    #[test]
    fn root_results_cover_explicit_returns_without_borrowing_nested_results() {
        use hd_base::{NodeIdx, Symbol};
        use hd_tir::ir::{NONE, TirBuilder};
        let pool = InternPool::new();
        let reference = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted: false,
        });
        assert!(!super::result_holds_local(
            &pool,
            &Body::new(DefId::from_raw(1), BodyKind::Fn)
        ));
        let mut implicit = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = implicit.open_block();
        let value = implicit.const_value(Ty::I32, 7);
        let root = implicit.close_block(root, Some(value), Ty::I32, NodeIdx::NONE);
        let implicit = implicit.finish(root, &[]).expect("implicit result");
        assert!(!super::result_holds_local(&pool, &implicit));
        for (returned, nested, expected) in [
            (true, false, true),
            (false, true, false),
            (false, false, false),
        ] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = builder.open_block();
            if nested {
                let param =
                    builder.local(reference, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
                let sub = builder.open_sub(&[param]);
                let child = builder.open_block();
                let value =
                    builder.get(param, hd_tir::ir::ReadMode::Copy, reference, NodeIdx::NONE);
                builder.emit(Tag::Return, value.0, NONE, Ty::NEVER, NodeIdx::NONE);
                let child = builder.close_block(child, None, Ty::NEVER, NodeIdx::NONE);
                let fn_ty = pool.intern_ty(&TyData::Fn {
                    params: pool.list(&[reference]),
                    result: reference,
                    row: hd_types::RowId::EMPTY,
                    suspends: false,
                    inputs: hd_types::Inputs::Fixed,
                    deps: hd_types::FnDeps::NONE,
                });
                builder.close_sub(sub, child, fn_ty, NodeIdx::NONE);
            }
            let value = if returned {
                let param =
                    builder.local(reference, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
                builder.get(param, hd_tir::ir::ReadMode::Copy, reference, NodeIdx::NONE)
            } else {
                builder.const_value(Ty::I32, 7)
            };
            builder.emit(Tag::Return, value.0, NONE, Ty::NEVER, NodeIdx::NONE);
            let root = builder.close_block(root, None, Ty::NEVER, NodeIdx::NONE);
            let body = builder.finish(root, &[]).expect("explicit return body");
            assert_eq!(super::result_holds_local(&pool, &body), expected);
        }
        let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = builder.open_block();
        builder.emit(Tag::Return, NONE, NONE, Ty::NEVER, NodeIdx::NONE);
        let root = builder.close_block(root, None, Ty::NEVER, NodeIdx::NONE);
        let body = builder.finish(root, &[]).expect("void return");
        assert!(!super::result_holds_local(&pool, &body));
    }

    #[test]
    fn local_reference_results_are_not_lost_after_32_layers() {
        let pool = InternPool::new();
        let local = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted: false,
        });
        let mut nested = local;
        for _ in 0..64 {
            nested = pool.product(pool.list(&[nested]), None);
        }
        assert!(super::holds_local(&pool, nested));
    }

    #[test]
    fn local_reference_results_include_sums_and_hidden_borrows() {
        let pool = InternPool::new();
        let local = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted: false,
        });
        let sum = pool.intern_ty(&TyData::sum(pool.list(&[Ty::I32, local])));
        let opaque = pool.intern_ty(&TyData::Opaque {
            owner: DefId::from_raw(1),
            site: 0,
            borrows: true,
            args: hd_types::TyList::EMPTY,
            bound: Ty::I32,
        });
        let trait_value = pool.intern_ty(&TyData::TraitValue {
            def: DefId::from_raw(2),
            args: pool.list(&[local]),
            bindings: Vec::new(),
        });
        assert_eq!(
            [sum, opaque, trait_value].map(|ty| super::holds_local(&pool, ty)),
            [true; 3]
        );
    }

    #[test]
    fn local_reference_results_follow_value_shapes_not_function_signatures() {
        let pool = InternPool::new();
        let local = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: true,
            counted: false,
        });
        let counted = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted: true,
        });
        let through_counted = pool.intern_ty(&TyData::Ref {
            inner: local,
            mutable: true,
            counted: true,
        });
        let tuple_rest = pool.product(
            hd_types::TyList::EMPTY,
            Some(pool.intern_ty(&TyData::Adt(
                hd_types::AdtId::Declared(DefId::from_raw(1)),
                pool.list(&[local]),
            ))),
        );
        let function = pool.intern_ty(&TyData::Fn {
            params: pool.list(&[local]),
            result: local,
            row: hd_types::RowId::EMPTY,
            suspends: false,
            inputs: hd_types::Inputs::Fixed,
            deps: hd_types::FnDeps::NONE,
        });
        let hidden = pool.intern_ty(&TyData::Opaque {
            owner: DefId::from_raw(2),
            site: 0,
            borrows: false,
            args: pool.list(&[local]),
            bound: local,
        });
        for (ty, expected) in [
            (local, true),
            (counted, false),
            (through_counted, true),
            (tuple_rest, true),
            (function, false),
            (hidden, false),
            (Ty::I32, false),
        ] {
            assert_eq!(super::holds_local(&pool, ty), expected, "{ty:?}");
        }
    }

    /// Negative answers exhaust the shape. Repeating one child a thousand
    /// times at each layer must scan its edges without expanding its tree.
    #[test]
    fn local_reference_work_is_linear_at_width_1000_depth_20() {
        for (width, depth) in [(1usize, 1usize), (1000, 1), (1, 20), (1000, 20)] {
            let pool = InternPool::new();
            let mut nested = pool.intern_ty(&TyData::Ref {
                inner: Ty::I32,
                mutable: false,
                counted: true,
            });
            for _ in 0..depth {
                nested = pool.product(pool.list(&vec![nested; width]), None);
            }
            let mut work = 0;
            assert!(!super::holds_local_with(&pool, [nested], || work += 1));
            assert_eq!(work, width * depth + 2);
            let mut roots_work = 0;
            assert!(!super::holds_local_with(
                &pool,
                std::iter::repeat_n(nested, width),
                || roots_work += 1
            ));
            assert_eq!(roots_work, width * depth + width + 1);
        }
    }

    #[test]
    fn local_reference_results_walk_deep_types_without_native_recursion() {
        let pool = InternPool::new();
        let mut nested = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: false,
            counted: false,
        });
        for _ in 0..20_000 {
            nested = pool.product(pool.list(&[nested]), None);
        }
        let mut work = 0;
        assert!(super::holds_local_with(&pool, [nested], || work += 1));
        assert_eq!(work, 20_001);
    }

    /// The walk is iterative: a chain of 200,000 calls does not overflow
    /// the stack, and is owned from its far end.
    #[test]
    fn a_deep_call_chain_does_not_overflow() {
        let edges: Vec<(u32, u32)> = (0..200_000).map(|n| (n, n + 1)).collect();
        let order = RefCell::new(Vec::new());
        let mut scc = |members: &mut Vec<u32>, _: bool| order.borrow_mut().extend(&*members);
        let callees = |n: u32| edges.get(n as usize).map_or_default(|e| vec![e.1]);
        bottom_up(0, &|_| false, &mut |n| callees(n), &mut scc);
        let order = order.into_inner();
        assert_eq!(
            (order.len(), order[0], order[200_000]),
            (200_001, 200_000, 0)
        );
    }

    /// `width` chains of a read through a reference parameter, `depth`
    /// same-value coercions of it, and a read of a field through the
    /// last, which nothing uses; the place words of those last reads.
    fn dead_chains(width: usize, depth: usize) -> (Body, Vec<u32>) {
        use hd_tir::ir::{Coercion, Place, PlaceRoot, Proj, TirBuilder};
        let at = hd_base::NodeIdx::NONE;
        let pool = InternPool::default();
        let reference = pool.intern_ty(&TyData::Ref {
            inner: Ty::STRING,
            mutable: false,
            counted: false,
        });
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let x = b.local(
            reference,
            hd_base::Symbol::from_raw(0),
            local_flags::PARAM | local_flags::READ,
            at,
        );
        let mut words = Vec::new();
        for _ in 0..width {
            let whole = b.place(&Place::local(x));
            let mut v = b.emit(Tag::Read, whole, ReadMode::Use as u32, reference, at);
            for _ in 0..depth {
                v = b.coerce(Coercion::Identity, hd_tir::ir::NONE, v, reference, at);
            }
            let field = b.place(&Place {
                root: PlaceRoot::Value(v),
                proj: vec![Proj::Deref, Proj::Field(0)],
            });
            b.emit(Tag::Read, field, ReadMode::Use as u32, Ty::I32, at);
            words.push(field);
        }
        let root = b.close_block(root, None, Ty::VOID, at);
        // ruled out: each value precedes its use.
        (b.finish(root, &[]).expect("the chains build"), words)
    }

    fn dropped(width: usize, depth: usize) -> (usize, usize) {
        let (mut body, words) = dead_chains(width, depth);
        super::DEAD_WORK.with(|w| w.set(0));
        super::drop_dead_reads(&mut body, &words, &mut |_, _| true);
        let work = super::DEAD_WORK.with(std::cell::Cell::get);
        let left = body
            .tags
            .iter()
            .filter(|&&t| matches!(t, Tag::Read | Tag::Coerce))
            .count();
        (left, work)
    }

    #[test]
    fn a_dead_read_takes_the_values_only_it_used() {
        assert_eq!(dropped(3, 4).0, 0);
        // A read no word names stays, with its operands.
        let (mut body, words) = dead_chains(1, 2);
        super::drop_dead_reads(&mut body, &words[..0], &mut |_, _| true);
        assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Coerce).count(), 2);
    }

    /// The work per row stays flat from 1,000 chains to 10,000 and from
    /// depth 2 to depth 20: one counting pass, each row enters once.
    #[test]
    fn dead_reads_cost_linear_work_at_width_10000_and_depth_20() {
        for depth in [2, 20] {
            let (_, small) = dropped(1000, depth);
            let (left, large) = dropped(10_000, depth);
            assert_eq!(left, 0);
            assert!(
                large <= 10 * small + 16,
                "depth {depth}: {small} then {large}"
            );
            assert!(large <= 3 * 10_000 * (depth + 3), "depth {depth}: {large}");
        }
    }

    /// A call through member `0` of a struct literal a local holds, for
    /// `width` records, each nested `depth` literals deep.
    #[test]
    fn a_call_through_a_record_member_knows_its_item() {
        use hd_tir::ir::{Place, PlaceRoot, Proj, Providers, Ref, TirBuilder};
        let at = hd_base::NodeIdx::NONE;
        for depth in [1, 3] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            let mut calls = Vec::new();
            for _ in 0..4 {
                let def = b.refs_record(&[Ref(7)]);
                let targs = b.refs_record(&[Ref(hd_types::TyList::EMPTY.0)]);
                let mut v = b.emit(Tag::ItemRef, def, targs, Ty::BOOL, at);
                for _ in 0..depth {
                    let members = b.refs_record(&[v]);
                    v = b.emit(Tag::NewStruct, hd_tir::ir::NONE, members, Ty::STRING, at);
                }
                let r = b.local(
                    Ty::STRING,
                    hd_base::Symbol::from_raw(0),
                    local_flags::ASSIGNED,
                    at,
                );
                b.set(r, v, at);
                let member = b.place(&Place {
                    root: PlaceRoot::Local(r),
                    proj: vec![Proj::Field(0); depth],
                });
                let callee = b.emit(Tag::Read, member, ReadMode::Use as u32, Ty::BOOL, at);
                let args = b.call_args_record(&[], Providers::None);
                calls.push(b.emit(Tag::CallValue, callee.0, args, Ty::I32, at));
            }
            let root = b.close_block(root, None, Ty::VOID, at);
            let body = b.finish(root, &[]).expect("records");
            let sets = super::value_sets(&body);
            for call in calls {
                let made = super::known_value(&body, &sets, call.0 as usize);
                assert_eq!(made.map(|m| body.tags[m as usize]), Some(Tag::ItemRef));
            }
        }
    }
}
