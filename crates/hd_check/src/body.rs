//! Body checking (`crates/hd_check/DESIGN.md` (type checking) §1.4 to §1.6; `crates/hd_tir/DESIGN.md`
//! §4.13): one function body over the full parser's tree, typed with an
//! `InferTable` whose variable types live in the body's `LocalPool`, trait goals through the
//! `Solver` with fuel, TIR written through `TirBuilder`. User errors go to
//! the `DiagBuf`; a construct the checker does not carry yet is a
//! structured "not implemented", which stops a build.
//!
//! Expressions are in `expr`, calls and member lookup in `call`, patterns
//! and `match` in `pat`, annotations in `ty`.

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::AdtId;
use std::fmt::Write as _;

use crate::dep_results::RunLoans;
use hd_base::{
    DefId, Fuel, InferVar, LocalId, ModuleId, NotImplemented, Span, Stage, StageResult, Symbol,
};
use hd_diag::{Code, DiagBuf};
use hd_resolve::{FnSig, Item, ItemData, Lookup, ModuleScope, MustUse, Names, Src};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::Body;
use hd_tir::ir::ReadMode;
use hd_tir::ir::{
    BodyKind, Callee, Coercion, LoopMark, NONE, Ref, SubMark, Tag, TirBuilder, VerifyError,
    local_flags,
};
use hd_types::solver::{
    Answer, BodyMemo, BuiltinImpl, CanonGoal, EnvKey, Evidence, FailInfo, FailReason, GlobalMemo,
    Goal, ImplTable, ImplUniverseId, ImplView, Impls, ParamEnv, SolveCx, Solver, TraitRef,
};
use hd_types::{InferTable, ParamRef, Prim, RowId, Ty, TyData, TyList, VarKind, holds};

/// What a body sees: the run's tables, its module's scope, the items of
/// its closure and its view of the impls (owner tables and its impl
/// universe, `crates/hd_check/DESIGN.md` (trait solver) §3.2).
pub struct BodyCx<'a> {
    pub names: Names<'a>,
    pub src: Src<'a>,
    pub scope: &'a ModuleScope,
    pub lookup: &'a Lookup<'a>,
    pub impls: &'a ImplView<'a>,
    pub global: &'a GlobalMemo,
    pub solver: &'a dyn Solver,
    pub closure_sources: &'a dyn crate::closure_sources::ClosureSources,
    /// The methods of the closure by name, shared with the module's forked
    /// contexts ([`crate::fork`]).
    pub methods: std::sync::Arc<crate::MethodIndex>,
    /// The module's top-level bindings and its bodies' init facts.
    pub init: std::cell::RefCell<crate::init::ModuleInit>,
    /// The module's private callables with omitted result types (M1).
    pub results: std::cell::RefCell<crate::results::Results>,
    /// Every reference to `dbg` the module's bodies make, which a release
    /// build rejects in the user's own code (`module.dbg.release`).
    pub dbg_refs: std::cell::RefCell<Vec<crate::dbg::DbgRef>>,
    /// Optional source facts requested by tooling; absent on ordinary builds.
    pub source_facts: Option<std::cell::RefCell<crate::comparison::SourceFacts>>,
    /// The module's block-local declarations, lifted to hidden items
    /// (`crates/hd_tir/DESIGN.md` "Local items lift to hidden module items").
    pub locals: &'a hd_resolve::Locals,
    /// The module's declarations' parameter names by the bytes they
    /// enclose, made on the first name that reaches nothing
    /// ([`Self::is_enclosing_parameter`]).
    pub enclosing: std::cell::OnceCell<hd_resolve::EnclosingParams>,
    /// A closed receiver's candidates of a trait under this context's
    /// impl view, indexed by their trait arguments' heads, made on the
    /// first method call that asks ([`Ck::instantiations`]).
    pub instantiations: std::cell::RefCell<
        hd_base::HashMap<(Ty, DefId), std::sync::Arc<hd_types::solver::Instantiations>>,
    >,
    /// The module's traits by method name and where they are bound, made
    /// on the first method call and shared with the module's forked
    /// contexts.
    pub traits_in_scope: std::sync::Arc<crate::TraitsInScope>,
    /// The module's file as diagnostics name it, which a `dbg` line's
    /// location starts with (`module.dbg.location`).
    pub file_name: &'a str,
    /// The module's path as its declarations print, a single file's by its
    /// stem (`trait.typeid.name.package`, `trait.typeid.name.single-file`),
    /// which a step function's name starts with (`annot.step.name`).
    pub printed_module: &'a str,
    /// When the module's test code is checked, its `tests:` block.
    pub tests: Option<TestsView<'a>>,
    /// For a REPL input: the modules of its session, the input itself,
    /// `src/lib.hd` and the earlier inputs. A session is one scope, as a
    /// module is (`cli.repl.package.lib`), so a member one of them declares
    /// is visible to the input's bodies as their own module's. Empty for
    /// any other module.
    pub session: &'a [hd_base::PathId],
    /// The fuel of each body this context checks: `Fuel::BODY_DEFAULT`,
    /// or a smaller budget a test sets to reach `item-too-complex` fast.
    pub fuel: u64,
    /// Run the checked-body invariant verifier, selected once per compiler run.
    pub verify_tir: bool,
}

/// A module's `tests:` block, when its items are checked: its extent (a
/// second block is an error, `grammar.tests.once`, but sees the same), and
/// the scope inside it, which only code in the block sees (spec 03 "Tests
/// Blocks").
#[derive(Clone, Copy)]
pub struct TestsView<'a> {
    pub blocks: &'a [hd_base::Span],
    pub scope: &'a ModuleScope,
}

impl<'a> BodyCx<'a> {
    /// Whether `name` is a type, const or row parameter, or the `Self`,
    /// of a declaration around byte `at`: asked only for a name that
    /// reached nothing (`names.local-type.refs.impl`).
    pub(crate) fn is_enclosing_parameter(&self, name: &str, at: u32) -> bool {
        self.enclosing
            .get_or_init(|| hd_resolve::EnclosingParams::new(&self.src))
            .holds(name, at)
    }

    /// The module-level names seen at byte `at`: the `tests:` block's
    /// scope inside the block (`names.tests.inside-only`), else the
    /// module's.
    #[must_use]
    pub fn scope_at(&self, at: u32) -> &'a ModuleScope {
        match self.tests {
            Some(t) if t.blocks.iter().any(|b| b.lo <= at && at < b.hi) => t.scope,
            _ => self.scope,
        }
    }
}

impl BodyCx<'_> {
    /// The declarations the solver's compiler-supplied rows read
    /// (`crates/hd_check/DESIGN.md` (trait solver) §3.9), with the value
    /// rule's decisions under this lookup alone kept in `local`
    /// ([`crate::value::SolverDecls`]).
    pub(crate) fn decls<'m>(
        &self,
        local: &'m mut crate::value::InlineDecls,
    ) -> crate::value::SolverDecls<'_, 'm> {
        crate::value::SolverDecls::new(self.lookup, self.names, self.global, local)
    }

    /// The table an impl row of a solver answer lives in.
    #[must_use]
    pub fn impl_table(&self, m: ModuleId) -> Option<&ImplTable> {
        Impls::Owned(self.impls).table(m)
    }
}

/// What a check stops with when the body's fuel runs out, in its own
/// steps or the solver's: the body's entry turns it into
/// `item-too-complex` (`too_complex`).
const OUT_OF_FUEL: &str = "the body's fuel ran out";

pub(crate) fn out_of_fuel<T>() -> StageResult<T> {
    Err(NotImplemented::out_of_fuel(Stage::Body, OUT_OF_FUEL))
}

/// The outcomes immediate and delayed `Implements` proofs consume.
/// Candidate lists are not proofs; fuel exhaustion remains a stage error.
#[derive(Debug)]
pub(crate) enum ProofAnswer {
    Holds {
        evidence: Evidence,
        learned: Vec<(InferVar, Ty)>,
    },
    Fails(Box<FailInfo>),
    /// A marker's part grows past `TYPE_DEPTH` (`FailReason::TypeTooLarge`).
    TooLarge,
    Stalled,
    Overflow,
}

impl TryFrom<Answer> for ProofAnswer {
    type Error = NotImplemented;

    fn try_from(answer: Answer) -> StageResult<Self> {
        match answer {
            Answer::Holds {
                evidence, learned, ..
            } => Ok(Self::Holds { evidence, learned }),
            Answer::Fails(info) if info.reason == FailReason::TypeTooLarge => Ok(Self::TooLarge),
            Answer::Fails(info) => Ok(Self::Fails(info)),
            Answer::Stalled { .. } => Ok(Self::Stalled),
            Answer::Overflow => Ok(Self::Overflow),
            Answer::OutOfFuel => out_of_fuel(),
            Answer::Candidates(_) => Err(NotImplemented::bug(
                Stage::Body,
                "Implements proof requires a proof outcome, not candidates",
            )),
        }
    }
}

/// Whether a check stopped because its body's fuel ran out.
#[must_use]
pub fn is_out_of_fuel(e: &NotImplemented) -> bool {
    e.stage == Stage::Body && e.out_of_fuel
}

/// `types.limit.type-size.error`: a value's type nests deeper than
/// `hd_base::limits::TYPE_DEPTH`.
const TYPE_TOO_LARGE: &str =
    "this value's type nests deeper than the compiler allows; name a struct to wrap part of it";

/// The message of `type-too-large` for a type past the origin-slot limit
/// (`types.limit.references.error`), in a body and in a header.
pub(crate) const TOO_MANY_REFERENCES: &str = "this type holds more references than the compiler allows, counting each use of a part; keep them in a list";

/// The message of `item-too-complex`, in a body and in a header.
pub(crate) const TOO_COMPLEX: &str =
    "checking this item needs more steps than the compiler allows; split it into smaller items";

/// `fn.limit.complexity.error` (`crates/hd_check/DESIGN.md` (type
/// checking) §11.2): an item whose check ran out of fuel gets one
/// `item-too-complex` at `at`. The diagnostics reported before stay, and
/// its TIR is a single poison value.
pub(crate) fn too_complex(
    cx: &BodyCx<'_>,
    (item, kind): (DefId, BodyKind),
    at: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    poisoned((item, kind), at, cx.src.span(at), diags, cx.verify_tir)
}

/// [`too_complex`] for a function body, reported on the function's
/// header: where its header check reports a header goal that ran out
/// (`header::ItemCheck`), so an item whose header and body both run out
/// is one exact diagnostic, the duplicate dropped (§4.14).
pub(crate) fn fn_too_complex(
    cx: &BodyCx<'_>,
    item: DefId,
    at: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    poisoned(
        (item, BodyKind::Fn),
        at,
        cx.src.head_span(at),
        diags,
        cx.verify_tir,
    )
}

fn poisoned(
    (item, kind): (DefId, BodyKind),
    at: NodeRef<'_>,
    span: Span,
    diags: &mut DiagBuf,
    verify_tir: bool,
) -> StageResult<Body> {
    diags.error(Code::ItemTooComplex, span, TOO_COMPLEX);
    let mut b = TirBuilder::new(item, kind).with_verification(verify_tir);
    let blk = b.open_block();
    let p = b.emit(Tag::Poison, NONE, NONE, Ty::POISON, at.index());
    let root = b.close_block(blk, Some(p), Ty::POISON, at.index());
    b.finish(root, &[])
        .map_err(|e| VerifyError::bug(Stage::Body, "TIR verifier", &e))
}

/// An open closure: its builder mark, the scope depth at its start, its
/// result type.
/// One level of the available-keys stack (`crates/hd_check/DESIGN.md` (type checking) §5.2).
#[derive(Clone)]
pub(crate) enum RowFrame {
    /// A function's declared row: the bottom of a body's stack.
    Declared(RowId),
    /// The entry module's top level: every key is available.
    Any,
    /// A closure with a written row, or (`written: None`) the keys its
    /// body uses so far, which become its inferred row
    /// (`req.row.omitted.closure-row`).
    Closure {
        written: Option<RowId>,
        used: hd_types::RowData,
    },
    /// A private function's omitted row (`req.row.omitted.inferred-private`):
    /// the keys its body uses so far outside its own `$.with` blocks, and
    /// its calls of rows still open (`crates/hd_tir/DESIGN.md` "M3: inferred
    /// rows").
    Inferred {
        used: hd_types::RowData,
        edges: Vec<crate::results::RowEdge>,
    },
    /// The keys a `$.with` block binds.
    With(RowId),
    /// A test case's body: the keys the runner binds for it, and those of
    /// them the body uses so far, which become the case's row
    /// (`module.testing.unit-row.test-runner`,
    /// `module.testing.integration-row`).
    Profile { row: RowId, used: hd_types::RowData },
}

/// The checked primitive or writable-annotation category of a binding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LetMutKind {
    /// Its type is primitive (types.bind.let-mut-primitive-local).
    Primitive,
}

/// A set of locals kept in the order they were added, with a bit per local
/// so a membership question costs O(1) in any body. A checkpoint truncates
/// it, like the vectors it replaces, and the bits of the dropped entries
/// clear with them. rustc's `BitSet<Local>` answers the same question the
/// same way; the order list is what `truncate` needs.
#[derive(Default)]
pub(crate) struct LocalSet {
    list: Vec<LocalId>,
    bits: Vec<u64>,
}

impl LocalSet {
    pub fn contains(&self, l: LocalId) -> bool {
        crate::work::local_probes(1);
        self.bits
            .get(l.idx() / 64)
            .is_some_and(|w| w >> (l.idx() % 64) & 1 != 0)
    }

    pub fn push(&mut self, l: LocalId) {
        crate::work::local_probes(1);
        let (w, b) = (l.idx() / 64, l.idx() % 64);
        if self.bits.len() <= w {
            self.bits.resize(w + 1, 0);
        }
        if self.bits[w] >> b & 1 == 0 {
            self.bits[w] |= 1 << b;
            self.list.push(l);
        }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// The members, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = LocalId> + '_ {
        self.list.iter().copied()
    }

    pub fn truncate(&mut self, len: usize) {
        crate::work::local_probes(self.list.len().saturating_sub(len));
        while self.list.len() > len {
            if let Some(l) = self.list.pop() {
                self.bits[l.idx() / 64] &= !(1 << (l.idx() % 64));
            }
        }
    }
}

pub(crate) struct OpenSub {
    pub mark: SubMark,
    pub depth: usize,
    /// The first captured local the closure changes, if any: such a
    /// closure implements `FnMut` but not `Fn` (`fn.trait.read-only`).
    pub writes: Option<LocalId>,
}

/// Which mismatch errors an `expect` reports: a binary operator operand
/// or range bound is checked symmetrically, so it reports mixed integer
/// signedness instead of a plain mismatch, and never implicit narrowing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ExpectPosition {
    /// A binary operator operand or range bound.
    Operand,
    /// Any other position.
    General,
}

/// A guard's twin of its arm's binding (`flow.match.guard.borrow`): the
/// twin, the read that fills it, which starts the guard's block, and that
/// block, the guard's last instruction.
#[derive(Clone, Copy)]
pub(crate) struct GuardView {
    pub twin: LocalId,
    pub read: Ref,
    pub end: u32,
}

/// A guard of a match (`flow.match.guard.borrow.matched`): the read the
/// match matches, and the guard's instructions, from `start` to its
/// block `end`.
#[derive(Clone, Copy)]
pub(crate) struct MatchGuard {
    pub matched: Ref,
    pub start: u32,
    pub end: u32,
}

/// What a REPL expression input shows (`cli.repl.value`): `value`, of
/// type `ty`, and the type `shown` names. A place whose value does not
/// copy shows through a reference to it: `ty` is then `&shown`.
#[derive(Clone, Copy)]
pub(crate) struct ReplValue {
    pub value: Ref,
    pub ty: Ty,
    pub shown: Ty,
}

impl ReplValue {
    fn of(value: Ref, ty: Ty) -> Self {
        Self {
            value,
            ty,
            shown: ty,
        }
    }
}

pub(crate) struct Ck<'a, 'c> {
    pub cx: &'c BodyCx<'a>,
    /// Body-local append-only facts for tooling, recorded only when a tool
    /// asked: failed trials truncate them before publication.
    pub tool_facts: crate::comparison::SourceFacts,
    /// The operand types of each comparison fact, by index: an open
    /// literal class is decided only where the body settles, so the
    /// operands' primitives are read then.
    pub comparison_tys: Vec<(Ty, Ty)>,
    /// The sign-dependent instructions of each interpolated integer whose
    /// literal class was still open there, with that class: the widening
    /// `Conv` to `i64` (no helper), and the `signed_width` and
    /// `room_signed` calls with the unsigned helper each turns into.
    /// Where the body settles, an unsigned class turns each into its
    /// unsigned form (`settle_open_integer_writes`).
    pub open_integer_writes: Vec<(Ty, Ref, Option<DefId>)>,
    /// Each conversion accepted while a type in it was still open, as an
    /// `Identity` coercion, with the types it converted between: where
    /// the body settles, one whose types differ takes its explicit kind
    /// (`settle_open_coercions`).
    pub open_coercions: Vec<(Ref, Ty, Ty)>,
    /// The body's local pool: its types that hold inference variables.
    pub local: &'c hd_types::LocalPool,
    pub b: TirBuilder,
    pub infer: InferTable,
    pub(crate) scopes: crate::frames::Frames<HashMap<Symbol, LocalId>>,
    pub env: ParamEnv,
    /// Open loops: label and the type of their `break` values.
    pub loops: Vec<(LoopMark, Option<Ty>)>,
    pub diags: &'c mut DiagBuf,
    pub fuel: Fuel,
    pub memo: BodyMemo,
    pub(crate) reported_bounds: crate::reported_bounds::Reported<FailedBoundKey>,
    pub(crate) report_origins: crate::report_origins::Origins,
    /// Exact outer annotation/initializer nodes share their binding origin;
    /// nested constructions retain their own source nodes.
    pub(crate) annotation_origin: Option<(hd_base::NodeIdx, hd_base::NodeIdx)>,
    pub(crate) initializer_origin: Option<(hd_base::NodeIdx, hd_base::NodeIdx)>,
    /// Direct written source context, paired only by existing tuple traversal.
    pub(crate) annotation_payload: Option<hd_base::NodeIdx>,
    pub(crate) initializer_type: Option<hd_base::NodeIdx>,
    pub(crate) report_site: Option<crate::report_origins::Cause>,
    pub(crate) receiver_cause: Option<crate::report_origins::Cause>,
    pub(crate) receiver_cause_value: Option<Ref>,
    pub(crate) receiver_call_site: hd_base::NodeIdx,
    pub(crate) receiver_cause_used: bool,
    /// Locals predating a conditional traversal lose an ambiguous origin
    /// on assignment; no branch state map is copied or scanned.
    pub(crate) origin_conditional_floor: Option<usize>,
    pub(crate) origin_scope_floor: Option<u32>,
    /// Advice shares canonical query results across diagnostics, while its
    /// proof charges and inference trials stay separate from the body.
    pub advice_memo: BodyMemo,
    /// The value rule's decisions the solver made under this body's
    /// lookup alone ([`crate::value::SolverDecls`]).
    pub inline: crate::value::InlineDecls,
    /// The result type of the body or closure being checked.
    pub(crate) rets: crate::frames::Frames<Ty>,
    /// Opaque result inference is invariant; it never joins or inserts coercions.
    pub strict_rets: Vec<Ty>,
    /// Each opaque result type met, with its bound and the variable
    /// that stands for its hidden type.
    pub opaque_rets: Vec<(Ty, Ty, Ty)>,
    pub opaque_annotation: Option<(u32, bool)>,
    pub recursive_returns: Vec<Ty>,
    /// Type parameters by name: the impl's, then the function's.
    pub gens: hd_resolve::GenericScope<(Symbol, Ty)>,
    /// The const parameters among them, with their declared types
    /// (`types.generic.const.parameter`).
    pub const_gens: Vec<(Symbol, ParamRef, Prim)>,
    /// The `using` binding being checked (`flow.using.access.v2`).
    pub using_bind: bool,
    /// The locals bound with `using`, which are not reassignable
    /// (`flow.using.binding.v2`).
    pub using_locals: LocalSet,
    /// Whether each open lexical block has registered cleanup. A block is
    /// grouped as a TIR cleanup scope only when its own entry becomes true.
    pub cleanup_blocks: Vec<bool>,
    /// The direct call node allowed to consume an `@auto_closing` result as
    /// the current expression statement.
    pub auto_closing_statement: Option<hd_base::NodeIdx>,
    /// Whether the root function carries `@auto_closing`; nested closures do
    /// not inherit this permission for their returns.
    pub auto_closing_function: bool,
    /// A remote implementation method's public result, to which the
    /// function frame's exits widen ([`Ck::public_exit`]).
    pub(crate) public_ret: Option<Ty>,
    /// The call nodes of the open trailing-block calls, whose arguments'
    /// texts are unknown to a call-site record (`fn.caller.accessor.args.complete`).
    pub trailing_heads: Vec<hd_base::NodeIdx>,
    /// Set while a `@track_caller` function value's body is built: its call
    /// binds the place that creates the value (`fn.caller.value`).
    pub site_value: bool,
    /// The function each expression node that names one refers to, by the
    /// node's span: a call-site record names it for `dbg`'s
    /// `<fn name(..)>` (`module.dbg.value.function`).
    pub named_fns: hd_base::HashMap<(u32, u32), DefId>,
    /// The locals bound with `let mut`: a struct value in one changes in
    /// place (`types.value.writable-places`).
    pub mut_locals: LocalSet,
    /// The locals whose collection a change reaches in place (a push, an
    /// element or map store), which a closure capturing them shares
    /// (`fn.capture.cell.writes`).
    pub changed_locals: Vec<LocalId>,
    /// The `mut` parameters (and `mut self`) whose value is the callee's own
    /// copy, each with its `Parameter` node.
    pub mut_params: Vec<(LocalId, hd_base::NodeIdx)>,
    /// The pattern bindings below a reference that bind a copy of their
    /// payload (`ref.match.copy`), each with its binding node and the block
    /// whose statements see it. Recorded only when a tool requested facts.
    pub copied_bindings: Vec<(LocalId, hd_base::NodeIdx, hd_base::NodeIdx)>,
    /// Source-only mutable-address and written binding facts requested by tooling.
    pub ref_taken: LocalSet,
    pub mut_bindings: Vec<(LocalId, hd_base::NodeIdx, Option<LetMutKind>)>,
    pub self_ty: Option<Ty>,
    /// The available keys: the body's row, then closures and `$.with`
    /// blocks, innermost last.
    pub rows: Vec<RowFrame>,
    /// Row parameters by name: the impl's, then the function's.
    pub row_gens: Vec<(Symbol, hd_types::RowParamRef)>,
    /// The first generic parameter not visible while reading a local default.
    pub generic_default_from: Option<u16>,
    /// The generic local functions enclosing the code being checked,
    /// innermost last: a closure there takes their parameters
    /// (`Ck::closure_args`).
    pub generic_sources: Vec<crate::local::GenericSource>,
    /// The anonymous type parameter of each `impl Trait` parameter
    /// annotation of the generic local functions being checked, by its
    /// `ImplType` node (`types.impl-parameter.anonymous`).
    pub impl_params: Vec<(hd_base::NodeIdx, Ty)>,
    pub subs: Vec<OpenSub>,
    /// Goals on types not yet known at their use: bounds are solved at
    /// the end of the body, calls and projections also at the end of
    /// their statement.
    pub pending: Vec<PendingGoal>,
    pub region_uses: Vec<RegionUse>,
    /// Conditional marker queries, diagnosed only when their regions satisfy
    /// the retained proof; querying a marker adds no static requirement.
    pub marker_uses: Vec<(RegionUse, String)>,
    /// Type parameters an argument of type `never` was passed for, with no
    /// earlier error to have left that `never`: one that nothing else
    /// solves is `never` at the end of the body.
    pub never_args: Vec<Ty>,
    /// The literal classes that took the `usize` default, by class
    /// (`InferTable::class_of`): the types `flow.panic.report.fallback`
    /// reports.
    pub fell_back: HashSet<u32>,
    /// A member call's explicit method type arguments (`x.f::[T]()`),
    /// taken by the method's instantiation.
    pub method_targs: Vec<Ty>,
    /// The slots of member lists written before the member is known
    /// (`s.f::[3]()`, `S.f::[i32]`): each slot is a fresh variable, keyed
    /// here to its owner and argument nodes; `fresh_generics` parses it
    /// against the generics of the member the call resolves to.
    pub written_targs: HashMap<Ty, (hd_base::NodeIdx, hd_base::NodeIdx)>,
    /// `written_targs`' keys in insertion order: a trial's rollback
    /// removes the ones it added, since it frees their variables for
    /// reuse.
    pub written_log: Vec<Ty>,
    /// The receiver of the method call being checked is a trait value read
    /// through `&dyn` (`false`) or `&mut dyn` (`true`), written at the node
    /// (`trait.dyn.ref.member`).
    pub dyn_recv: Option<(bool, hd_base::NodeIdx)>,
    /// Inside an explicit type-argument list of an expression, where a
    /// named type may omit arguments the expression infers
    /// (`h.fact::[MaxLen]()`); a written type elsewhere infers nothing.
    pub in_explicit_targs: bool,
    /// The written-bound checks met while a generic local function's
    /// bounds and defaults are read, held until every bound is in the
    /// environment (`Ck::generic_local_fn`).
    pub header_waits: Option<Vec<crate::ty::WrittenBounds>>,
    /// The next call's default bodies: callee, type arguments and the
    /// values before the first argument (a receiver).
    pub default_owner: Option<(DefId, TyList, Vec<Ref>)>,
    /// The next call's defaults when the callee is a local function.
    pub local_defaults: Option<crate::local::LocalDefaults>,
    /// The parameter names and default closures of the local functions
    /// declared so far, by their name's local.
    pub local_forms: HashMap<LocalId, crate::local::LocalForm>,
    /// Whether the body or closure being checked suspends (a driver
    /// context for bang calls).
    pub suspends: Vec<bool>,
    /// The context a call written directly in this body is forbidden to
    /// suspend in: a default or fact expression, or a non-entry module's
    /// initialization (`req.drive.block-on.forbidden-contexts.v2`).
    pub forbidden: Option<&'static str>,
    /// The `suspends` depth of the default expression being checked: a bang
    /// call there is `suspension-forbidden-context`, not a call outside any
    /// suspension (`fn.default.suspends`).
    pub default_depth: usize,
    /// While a default expression is checked against an empty row: whether
    /// its `requirement-in-default` is reported yet.
    pub default_row: Option<bool>,
    /// The `:=` bindings that a path to this point may have skipped
    /// (`names.definite.skipped`).
    pub uninit: hd_base::HashSet<LocalId>,
    /// The `:=` bindings declared so far, with their scope's depth.
    pub bound: Vec<(LocalId, usize)>,
    /// The statement-form `:=` binding being checked: the one `ExprStmt`
    /// child that may grant its closure a self-name
    /// (`fn.recursion.closure.binding`). A chain member is not it.
    pub stmt_binding: Option<hd_base::NodeIdx>,
    /// The statement being checked, innermost: where a fix-it that needs
    /// a statement of its own inserts it.
    pub cur_stmt: Option<hd_base::NodeIdx>,
    /// What the condition just checked leaves on its true and false paths.
    pub cond_flow: Option<crate::init::CondFlow>,
    /// The node of each literal constant, for range diagnostics, and
    /// whether a `-` negated it.
    pub lit_nodes: Vec<(Ref, hd_base::NodeIdx, bool)>,
    /// The constants of decimal literals larger than `u64::MAX`, clamped
    /// to the maximum where parsed: never in range
    /// (`types.literal.int-range`).
    pub overflow_lits: Vec<Ref>,
    /// Each `-` applied to a number whose type was still open, with its
    /// operand type: checked once the type is final
    /// (`expr.arith.unary-minus`).
    pub neg_nodes: Vec<(Ty, hd_base::NodeIdx)>,
    /// The literal node being checked as the argument of its literal
    /// function (`expr.literal-fn.ordinary-call`).
    pub lit_arg: Option<hd_base::NodeIdx>,
    /// Checking a module's top-level statements: the module path.
    pub module_init: Option<String>,
    /// The top-level statement being checked.
    pub init_stmt: u32,
    /// The first inference variable of the top-level statement being
    /// checked, and whether its simple bindings may be constant-initialized
    /// (`module.init.constant`): not in a REPL input, whose bindings a
    /// later input may reassign.
    pub init_vars: (usize, bool),
    /// The simple bindings the module's top-level statements declare, by
    /// the first statement that does: a read of one from an earlier
    /// statement is a read before initialization.
    pub later_names: hd_base::HashMap<hd_base::Symbol, u32>,
    /// A REPL input that is one expression: that statement, then what
    /// shows it once checked (`cli.repl.value`).
    pub shown: Option<(hd_base::NodeIdx, Option<ReplValue>)>,
    /// What this body reads and calls (module initialization).
    pub facts: crate::init::InitFacts,
    /// The undo log of the body state a trial changes in place: local
    /// flags, init facts, the possibly-uninitialized set and the row
    /// frames (rule TC-5). Written only while a checkpoint is open.
    pub undo: Vec<crate::trial::BodyUndo>,
    /// Local references (`local_refs.rs`): the `&` each binding inferred
    /// from another local takes its type from, the locals whose capture
    /// reported, and the types the body and its signature write.
    pub ref_origins: HashMap<LocalId, hd_base::TokenIdx>,
    pub ref_captured: HashSet<LocalId>,
    /// The closure literals written for a scoped parameter
    /// (`ref.generic.outlives.argument`), by node: the callee cannot keep
    /// one past the call, so its captures end with what holds it
    /// (`ref.move.capture.live`).
    pub scoped_closures: HashSet<hd_base::NodeIdx>,
    /// The body's run-time loan sites and their holders, from its region
    /// solution, placed as statements when the body is finished
    /// (`hd_tir::own::loans`).
    pub run_loans: Option<RunLoans>,
    /// The source starts of bound method references whose local receiver
    /// already reported `local-reference-escapes`, so the result checks
    /// report no second one there.
    pub bound_escapes: HashSet<u32>,
    /// The references `box(e)` makes, as opposed to the counted address
    /// of a loop's cursor (`ref.generic.outlives.box`).
    pub boxes: HashSet<u32>,
    /// The closure expression currently checked as an argument for a bare
    /// `F < Fn(..)` parameter or a type parameter field. Only that closure
    /// may capture local references (`ref.generic.outlives.argument`).
    pub local_capture_argument: Option<hd_base::NodeIdx>,
    /// Each closure expression that changes a captured local, with the
    /// first such local (`fn.trait.read-only`).
    pub closure_writes: HashMap<hd_base::NodeIdx, LocalId>,
    /// Each closure expression whose parameter annotations write a
    /// lifetime: the lifetime each local reference slot of its inputs
    /// writes, in [`hd_types::Types::ref_slots`] order, 0 where none, `k`
    /// the `k`-th lifetime in scope (`fn.type.lifetime.call.written.closure`).
    pub closure_lifetimes: HashMap<hd_base::NodeIdx, Vec<u16>>,
    /// Each value a binding annotated with `&'static T` somewhere in its
    /// type is bound to, and the reference slots written `'static`, in
    /// [`hd_types::Types::ref_slots`] order: one checked edge into
    /// `'static` per slot (`ref.static.source.error`).
    pub static_values: Vec<(Ref, Box<[u32]>)>,
    /// Global stores without an annotation on the value, including
    /// pattern bindings and reassignments (ref.local.escape.top-level).
    pub global_values: Vec<Ref>,
    /// The `&'static` type nodes of the `let` annotation being lowered,
    /// sorted, when [`Self::static_slots`] places each on its slot: the
    /// body types whose `'static` is checked, by [`Self::static_values`].
    /// Elsewhere in a body a lifetime is not yet
    /// (`ref.lifetime.not-yet.body`).
    pub static_annotation: Vec<hd_base::NodeIdx>,
    /// The reference slots an explicit type argument writes `'static`,
    /// by the node naming the callee and the argument's written position
    /// (`ref.static.form`): each argument there takes only a static
    /// source, as a `let` annotation's does.
    pub static_targs: HashMap<(hd_base::NodeIdx, u16), Box<[u32]>>,
    /// The lifetimes in scope while a closure parameter annotation that
    /// may write them is lowered (`fn.type.lifetime.call.written.closure`):
    /// elsewhere a body's written lifetime is not checked yet
    /// (`ref.lifetime.not-yet.body`).
    pub written_lifetimes: Option<Vec<String>>,
    /// The initializer of each unannotated binding, where a `box(...)`
    /// fix-it boxes the value at its declaration (`req.ref.install-value.fix`).
    pub local_inits: HashMap<LocalId, hd_base::NodeIdx>,
    pub declared_tys: HashSet<Ty>,
    /// A generic local function call's node, own type arguments and
    /// written-argument count. Its call is indirect, so no `Callee`
    /// record keeps these for the local-reference escape check.
    pub local_ref_call_targs: Vec<(hd_base::NodeIdx, Vec<Ty>, usize)>,
    /// The function type a callee of a type that is no function type,
    /// as an `impl FnMut(&mut T) -> R` parameter, is called as: its `Fn`
    /// or `FnMut` bound's (`fn_bound_type`), whose map the call's
    /// dependent results line up (`fn.type.lifetime.call`, #3094).
    pub fn_bounds: HashMap<Ty, Ty>,
    /// The checkpoints taken and not yet rolled back or committed.
    pub open_trials: u32,
    /// The promoted variables of open recursive-row trials, keyed by
    /// source argument or requirement use, and the current body's variables.
    pub row_banks: Vec<HashMap<crate::rows::RowOrigin, Ty>>,
    pub row_sources: Vec<(Ty, crate::rows::RowOrigin)>,
    pub local_rows: Option<crate::local_rows::LocalRows>,
    /// A pipe's value while its step is checked (`_`).
    pub placeholder: Option<(Ref, Ty)>,
    /// A bare pipe step's piped value, which stands for the argument node
    /// at this index (`expr.pipe.bare.call`).
    pub pipe_arg: Option<(hd_base::NodeIdx, (Ref, Ty))>,
    /// A method chain's receiver call, already checked: the value its
    /// node stands for when the next link checks it (`Ck::chain_receivers`).
    pub chain_recv: Option<(hd_base::NodeIdx, (Ref, Ty))>,
    /// The root of a method receiver's projection chain, already checked
    /// by [`Ck::auto_address`]: the value its node stands for when the
    /// receiver is checked, so the root is evaluated once
    /// (`expr.place.receiver`). It lives only inside that call, and a
    /// rolled-back trial leaves it as it found it.
    pub place_root: Option<(hd_base::NodeIdx, (Ref, Ty))>,
    /// The type [`Ck::peek_place_ty`] gives that root's node.
    pub peek_root: Option<(hd_base::NodeIdx, Ty)>,
    /// The operands of a compound element store's place, its keys and a
    /// computed root, already checked in source order before its right
    /// side ([`Ck::place_operands`], `expr.assign.compound.index-place`):
    /// the value each node stands for while the store's projections are
    /// lowered after that right side. Pushed and popped by the one store,
    /// or by the one element a write goes through, whose key's type
    /// chooses `Index` or `IndexMut` before any projection.
    pub place_operands: Vec<(hd_base::NodeIdx, (Ref, Ty))>,
    /// That store's right side, already checked as the operand of its
    /// operator: the right-side node, the operator, and the operand.
    pub compound_operand: Option<(hd_base::NodeIdx, (TokenKind, Ref, Ty))>,
    /// A tuple assignment's element for one leaf, already checked: the
    /// value its right-side node stands for while the leaf stores it.
    pub assigned_part: Option<(hd_base::NodeIdx, (Ref, Ty))>,
    /// Checking the call a bare pipe step stands for.
    pub bare_step: bool,
    /// The next `for` loop's `else` suite and the loop's result type.
    pub loop_else: Option<(NodeRefIdx, Ty)>,
    /// The function body block, for `missing-return-value`.
    pub fn_body: Option<NodeRefIdx>,
    /// Whether the function omits its result type: its result is
    /// inferred, never `void` by declaration, so a final value is not a
    /// `void-final` error even when checking runs with a `void` want.
    pub result_omitted: bool,
    /// The function's crossing parameters (`fn.crossing.parameter`): each
    /// local with its marker.
    pub crossing_params: Vec<(LocalId, DefId)>,
    /// The name nodes where reading a crossing parameter is allowed: a
    /// call's callee, or a whole argument for another crossing parameter
    /// (`fn.crossing.parameter.uses`).
    pub crossing_uses: HashSet<hd_base::NodeIdx>,
    /// The `Closure` instructions written for a crossing parameter: their
    /// captures are copied or moved, never shared (`fn.crossing.mode`).
    pub crossing_closures: Vec<(u32, DefId)>,
    /// The closure literals being written for a `Wire` or `Send` crossing
    /// parameter, with their markers, innermost last, and what lifting a
    /// `Wire` one left for the call (`fn.crossing.lift`).
    pub crossing_literals: Vec<(hd_base::NodeIdx, DefId)>,
    pub wire_lifted: Option<crate::wire_crossing::WireLift>,
    /// Each lifted literal's captures tuple, with the name of the binding
    /// each of its fields was: the move rules check the literal's reads of
    /// a field as reads of that binding (`fn.crossing.once`).
    pub lifted_captures: HashMap<LocalId, Vec<hd_base::Symbol>>,
    /// The body block of the step function being checked, whose captures
    /// are its parameters: those are checked `Wire` at the parameters
    /// themselves, every one (`annot.step.wire`), not as captures.
    pub step_block: Option<hd_base::NodeIdx>,
    /// How many `step_do!` arguments, a step function's body among them,
    /// enclose the expression being checked (`cli.lint.nested-step`).
    pub step_depth: u32,
    /// The tail expression of the function body block, when it is an `if`
    /// without `else`: that `if` is `missing-return-value`, not a value
    /// `if` (`flow.if.value.else` reports every other value position).
    pub fn_body_tail: Option<hd_base::NodeIdx>,
    /// The function header's written requirement row, which a
    /// `missing-requirement` shows with its expansion
    /// (`req.row.alias.diagnostics.expanded`).
    pub written_row: Option<NodeRefIdx>,
    /// Declaring a `let` pattern's names: whether it has an annotation.
    pub let_view: Option<bool>,
    /// Set when `declare_pattern` rejected a pattern; its arm then takes
    /// no part in the reachability and exhaustiveness checks.
    pub pattern_rejected: bool,
    /// While a match arm's pattern is declared: the subject types its arms
    /// so far named an unknown variant of. One mistaken idea of the type
    /// (`.Some` and `.None` on a `Result`) is one `unknown-variant` per
    /// match and type, not one per arm (§4.14). Cost: a scan of this list,
    /// on an error only; it holds one entry per distinct mistaken type.
    pub unknown_variant_tys: Option<Vec<Ty>>,
    /// While a pattern is declared below a local reference's read: the
    /// binding mode, `Some(true)` for `&mut`, `Some(false)` once a `&`
    /// is crossed (`ref.match.borrow`).
    pub pattern_below_ref: Option<bool>,
    /// The pattern bindings that take a reference to their payload rather
    /// than a copy, and whether it is `&mut` (`ref.match.borrow`).
    pub ref_bound: HashMap<LocalId, bool>,
    /// Per local function's default closure, keyed by its parameter's
    /// node and then by its hidden local: the earlier parameters its call
    /// lends (`fn.default.earlier-borrows`), bit `k` for parameter `k`.
    pub default_lends: HashMap<hd_base::NodeIdx, u32>,
    pub default_lends_local: HashMap<LocalId, u32>,
    /// The twin each guarded arm's binding has while its guard runs
    /// (`flow.match.guard.borrow`).
    pub guard_bindings: Vec<GuardView>,
    /// Each match guard and the value its match reads
    /// (`flow.match.guard.borrow.matched`).
    pub match_guards: Vec<MatchGuard>,
    /// The first instruction of the decision tree being built.
    pub decision_start: usize,
    /// Whether a guard of that decision views a binding
    /// (`flow.match.guard.borrow`).
    pub decision_views: bool,
    /// The read of a local's place that decision matches, which its
    /// bindings read through to that place (`ref.move.pattern`), or
    /// `NONE`.
    pub decision_root: Ref,
    /// Source bindings for unread-suspension checks and optional tooling
    /// facts, each with the node whose first identifier names it: its
    /// declaring node, or a recursive closure's binding pattern.
    pub user_locals: Vec<(LocalId, hd_base::NodeIdx)>,
    /// Whether the body read a name that a failed `use` poisoned, or a
    /// local whose declared type is poison (a header parameter's type in
    /// error): its poison types come from that error, not from a failed
    /// inference.
    pub read_poison_name: bool,
    /// Whether a value or local of the body has more origin slots than
    /// `types.limit.references` allows; the body's dependent-result
    /// checks are skipped.
    too_many_slots: bool,
    /// The source spans of expressions checked against a poisoned expected
    /// type: the error that poisoned it is already reported, so the end of
    /// the body does not report their unsolved types again.
    pub absorbed: Vec<hd_base::Span>,
    /// The projections being normalized, outermost first
    /// (`Ck::normalized`): one met again is a cycle of bindings.
    pub norm_stack: Vec<Ty>,
    /// The projections whose cycle or depth limit this body reported.
    pub norm_reported: HashSet<Ty>,
    /// The function's parameter types and written result type, which its
    /// header check walked (`trait.assoc.projection.depth`,
    /// `trait.assoc.projection.cycle`).
    pub header_tys: Vec<Ty>,
    /// The spans, as offsets, with a `trait-resolution-depth` error
    /// ([`Ck::depth_err`]).
    pub depth_at: HashSet<(u32, u32)>,
    /// The stack depth a failed normalization poisons down to: each
    /// frame at or above it returns poison.
    pub norm_cut: Option<usize>,
    /// Arguments of an instantiation choice inferred once, before its
    /// trials (`crates/hd_check/DESIGN.md` (type checking) §2.5 "Trial cost"): node, value, type.
    pub pre_args: Vec<(NodeRefIdx, Ref, Ty)>,
    /// Each bounded type's clauses indexed by the method names their
    /// traits declare ([`crate::call::BoundMethods`]).
    pub(crate) bound_methods: HashMap<Ty, crate::call::BoundMethods>,
    /// Call parameters named only in bounds that call inference left
    /// unsolved (§2.4 step 9): variable, call, and whether a bound allows
    /// several instantiations. Decided at the end of the statement.
    pub open_params: Vec<(Ty, NodeRefIdx, bool)>,
    /// The type variables of function references (spec 07, Generic
    /// Function Values): variable, its default, and the reference.
    /// Decided at the end of the statement.
    pub ref_params: Vec<(Ty, Option<Ty>, NodeRefIdx)>,
    /// A call's type variables, closed at the end of the body, when the
    /// impls and loops that wait on them are settled.
    pub call_params: Vec<(Ty, NodeRefIdx)>,
    /// A trait-qualified associated call's `Self`, closed at the end of
    /// the body: inference from the arguments and the expected type may
    /// still determine it (`trait.assoc-call.trait.undetermined`).
    pub assoc_self: Vec<(Ty, NodeRefIdx)>,
    /// Checking a template's method at a derivation opt-in: the opt-in
    /// (`annot.template.checked`).
    pub opt_in: Option<&'c crate::derive::OptIn>,
    /// The structure protocol calls of an opt-in's template body: the
    /// `Structure` method and its walker, describer or source type.
    pub structure_calls: Vec<(DefId, Ty)>,
    /// Checking a tuple template's method for its plan: where its member
    /// steps go (`crates/hd_check/DESIGN.md` (trait solver) §3.9).
    pub plan_sink: Option<&'c std::cell::RefCell<Vec<hd_types::solver::MemberStep>>>,
    /// The least-common-type sites being joined (`types.lct.sites`), by
    /// join variable, with the values each has joined.
    pub joins: crate::join::Joins,
    /// The byte of the statement being checked: the local declarations
    /// whose extent holds it are in scope (`names.local-type.name`).
    pub at: u32,
    /// The stretch of the module between local impls' ends that `at` is
    /// in ([`hd_resolve::Locals::impl_stretch`]): the local impls in scope
    /// there (`trait.impl.local.lookup`) change only with it.
    pub impl_stretch: usize,
    /// The module the body is written in: a member is visible from it
    /// when declared there or `pub` (`names.visible.field-method`).
    pub module: hd_base::PathId,
    /// Checking a test registration call in test position: the next call
    /// of a registration function registers test cases instead of being
    /// misplaced (`module.testing.direct-call`).
    pub registering: bool,
    /// Calls of open rows under a written row: each edge and that row,
    /// checked once the open rows are solved.
    pub row_waits: Vec<(crate::results::RowEdge, RowId)>,
    /// The generic local functions declared so far, by their name's local
    /// (`sub_flags::GENERIC`): a read of one instantiates it.
    pub local_generics: HashMap<LocalId, crate::local::LocalGeneric>,
    /// The keys of each row the body asks for a key, indexed on its first
    /// question ([`crate::rows::KeyIndex`]); a row's keys never change.
    pub row_keys: std::cell::RefCell<HashMap<RowId, std::rc::Rc<crate::rows::KeyIndex>>>,
    /// The owner of the body's type parameters, whose parameter numbers a
    /// generic local function's own parameters continue
    /// (`hd_mono::subst`).
    pub gen_owner: DefId,
    /// The next free parameter number of `gen_owner`.
    pub next_gen: u16,
    /// Whether the body is a `by Structure` template's, which names no
    /// top-level binding (`module.package.template-private.no-binding`).
    pub in_template: Option<DefId>,
}

/// A node index kept for a later diagnostic.
pub(crate) type NodeRefIdx = hd_base::NodeIdx;

/// Which literals of a waiting goal take their defaults before it is
/// solved again at the end of the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Defaults {
    /// None: with the types inference knows so far; an open literal
    /// class leaves the goal waiting (`types.literal.local.obligation`).
    None,
    /// The receiver's.
    Receiver,
    /// The trait arguments' too.
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RegionSource {
    Bound(ParamRef, usize),
    Value(Ref, Ty),
}

pub(crate) type RegionUse = (
    NodeRefIdx,
    RegionSource,
    TraitRef,
    hd_types::solver::RegionObligations,
);

/// Why a caller supplies the failed type. This replaces the former bool
/// without increasing the existing report's size.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoundReportKind {
    Primary,
    Constructor,
    Dependent,
    ImplPrerequisite,
}

/// The caller's failed type and its obligation cause.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoundReport {
    pub root: Ty,
    pub kind: BoundReportKind,
    pub cause: Option<crate::report_origins::Cause>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FailedBoundKey {
    leaf: CanonGoal,
    origin: (hd_base::FileId, u32, u32),
    root: Ty,
    env: EnvKey,
    universe: ImplUniverseId,
    stretch: usize,
}

/// A goal that waited for inference, with the node it arose at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingGoal {
    /// Actual value dependency and eventual call result, never a type guess.
    pub operand: Ref,
    pub result: Ref,
    pub region_source: Option<RegionSource>,
    pub report: Option<BoundReport>,
    pub tref: TraitRef,
    pub at: NodeRefIdx,
    pub kind: Waiting,
}

/// What a waiting goal decides once its types are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiting {
    /// A bound: whether it holds, retaining its diagnostic when deferred.
    Bound {
        code: Code,
        method: DefId,
        context_bound: Ty,
    },
    /// The impl of a call of the trait method `method`: what it learns
    /// fixes the trait's arguments, and the call's choice is settled from
    /// it.
    Call { method: DefId },
    /// The projection `assoc` of the goal's trait, which `var` stands
    /// for until then, at `site`. A failure is the call's bound's to
    /// report.
    Project {
        assoc: DefId,
        var: Ty,
        site: ProjectSite,
    },
}

/// Where an opened projection stands, which says how a mismatch between
/// the type it names and the type its variable met is reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectSite {
    /// A call's result: the variable met the type the context expects.
    Result,
    /// Part of a parameter type: the variable met the argument's type.
    Argument,
}

/// The checker of one body: the item whose parameters and bounds are in
/// scope (`env`), the TIR item and kind, its result and row.
/// On the heap: a `Ck` is 6 KiB, and a caller's frame stays small
/// while it checks the body below it (#2423).
pub(crate) fn new_ck<'a, 'c>(
    cx: &'c BodyCx<'a>,
    local: &'c hd_types::LocalPool,
    env: DefId,
    item: DefId,
    kind: BodyKind,
    (ret, row): (Ty, RowId),
    diags: &'c mut DiagBuf,
) -> Box<Ck<'a, 'c>> {
    let pool = cx.names.pool;
    let mut ck = hd_base::stack::on_heap(|| Ck {
        cx,
        local,
        tool_facts: crate::comparison::SourceFacts::default(),
        comparison_tys: Vec::new(),
        open_integer_writes: Vec::new(),
        open_coercions: Vec::new(),
        b: TirBuilder::new(item, kind).with_verification(cx.verify_tir),
        infer: InferTable::default(),
        scopes: crate::frames::Frames::new(HashMap::default()),
        env: ParamEnv::default(),
        loops: Vec::new(),
        diags,
        fuel: Fuel::new(cx.fuel),
        memo: BodyMemo::default(),
        reported_bounds: crate::reported_bounds::Reported::default(),
        report_origins: crate::report_origins::Origins::default(),
        annotation_origin: None,
        initializer_origin: None,
        annotation_payload: None,
        initializer_type: None,
        report_site: None,
        receiver_cause: None,
        receiver_cause_value: None,
        receiver_call_site: hd_base::NodeIdx::NONE,
        receiver_cause_used: false,
        origin_conditional_floor: None,
        origin_scope_floor: None,
        advice_memo: BodyMemo::default(),
        inline: crate::value::InlineDecls::default(),
        rets: crate::frames::Frames::new(ret),
        strict_rets: vec![],
        opaque_rets: vec![],
        opaque_annotation: None,
        recursive_returns: vec![],
        gens: hd_resolve::GenericScope::default(),
        const_gens: Vec::new(),
        using_bind: false,
        using_locals: LocalSet::default(),
        cleanup_blocks: Vec::new(),
        auto_closing_statement: None,
        auto_closing_function: false,
        public_ret: None,
        trailing_heads: Vec::new(),
        site_value: false,
        named_fns: hd_base::HashMap::default(),
        mut_locals: LocalSet::default(),
        changed_locals: Vec::new(),
        mut_params: Vec::new(),
        copied_bindings: Vec::new(),
        ref_taken: LocalSet::default(),
        mut_bindings: Vec::new(),
        self_ty: None,
        rows: vec![
            if kind == BodyKind::Init && !pool.row_data(row).params.is_empty() {
                RowFrame::Any
            } else {
                RowFrame::Declared(row)
            },
        ],
        row_gens: Vec::new(),
        generic_default_from: None,
        generic_sources: Vec::new(),
        impl_params: Vec::new(),
        subs: Vec::new(),
        pending: Vec::new(),
        region_uses: Vec::new(),
        marker_uses: Vec::new(),
        never_args: Vec::new(),
        fell_back: HashSet::default(),
        method_targs: Vec::new(),
        written_targs: HashMap::default(),
        written_log: Vec::new(),
        dyn_recv: None,
        in_explicit_targs: false,
        header_waits: None,
        default_owner: None,
        local_defaults: None,
        local_forms: HashMap::default(),
        suspends: vec![false],
        uninit: hd_base::HashSet::default(),
        bound: Vec::new(),
        stmt_binding: None,
        cur_stmt: None,
        cond_flow: None,
        forbidden: (kind == BodyKind::Default).then_some("a default or fact expression"),
        default_depth: 1,
        default_row: None,
        lit_nodes: Vec::new(),
        overflow_lits: Vec::new(),
        neg_nodes: Vec::new(),
        read_poison_name: false,
        too_many_slots: false,
        absorbed: Vec::new(),
        lit_arg: None,
        module_init: None,
        init_stmt: 0,
        init_vars: (0, false),
        later_names: hd_base::HashMap::default(),
        shown: None,
        facts: crate::init::InitFacts::default(),
        undo: Vec::new(),
        ref_origins: HashMap::default(),
        ref_captured: HashSet::default(),
        scoped_closures: HashSet::default(),
        run_loans: None,
        bound_escapes: HashSet::default(),
        boxes: HashSet::default(),
        local_capture_argument: None,
        closure_writes: HashMap::default(),
        closure_lifetimes: HashMap::default(),
        static_values: Vec::new(),
        global_values: Vec::new(),
        static_annotation: Vec::new(),
        static_targs: HashMap::default(),
        written_lifetimes: None,
        local_inits: HashMap::default(),
        declared_tys: HashSet::default(),
        local_ref_call_targs: Vec::new(),
        fn_bounds: HashMap::default(),
        open_trials: 0,
        row_banks: Vec::new(),
        row_sources: Vec::new(),
        local_rows: None,
        placeholder: None,
        pipe_arg: None,
        chain_recv: None,
        place_root: None,
        place_operands: Vec::new(),
        compound_operand: None,
        peek_root: None,
        assigned_part: None,
        bare_step: false,
        loop_else: None,
        fn_body: None,
        result_omitted: false,
        crossing_params: Vec::new(),
        crossing_uses: HashSet::default(),
        crossing_closures: Vec::new(),
        crossing_literals: Vec::new(),
        wire_lifted: None,
        lifted_captures: HashMap::default(),
        step_block: None,
        step_depth: 0,
        fn_body_tail: None,
        written_row: None,
        let_view: None,
        pattern_rejected: false,
        unknown_variant_tys: None,
        pattern_below_ref: None,
        ref_bound: HashMap::default(),
        default_lends: HashMap::default(),
        default_lends_local: HashMap::default(),
        guard_bindings: Vec::new(),
        match_guards: Vec::new(),
        decision_start: 0,
        decision_views: false,
        decision_root: Ref(NONE),
        user_locals: Vec::new(),
        norm_stack: Vec::new(),
        norm_reported: HashSet::default(),
        depth_at: HashSet::default(),
        header_tys: Vec::new(),
        norm_cut: None,
        pre_args: Vec::new(),
        bound_methods: HashMap::default(),
        open_params: Vec::new(),
        ref_params: Vec::new(),
        call_params: Vec::new(),
        assoc_self: Vec::new(),
        opt_in: None,
        structure_calls: Vec::new(),
        plan_sink: None,
        joins: crate::join::Joins::default(),
        at: 0,
        impl_stretch: 0,
        module: cx.names.module_node(item),
        registering: false,
        row_waits: Vec::new(),
        local_generics: HashMap::default(),
        row_keys: std::cell::RefCell::default(),
        gen_owner: env,
        next_gen: 0,
        in_template: None,
    });
    // No local declaration holds byte 0: every local impl starts hidden.
    ck.move_to(0);
    let Some(it) = cx.lookup.item(env) else {
        return ck;
    };
    // The owner's parameters and bounds: an impl's, or a trait's `Self`.
    if let ItemData::Method { owner, .. } = &it.data
        && let Some(o) = cx.lookup.item(*owner)
    {
        match &o.data {
            ItemData::Impl {
                self_ty,
                kind,
                trait_,
                trait_args,
                ..
            } => {
                ck.self_ty = Some(*self_ty);
                // A `by Structure` template's target has the structure
                // protocol by construction, and implements the derived
                // trait through the instance (annotations, "Templates",
                // `annot.template.qualified-self`).
                if matches!(
                    kind,
                    hd_resolve::ImplKind::Template
                        | hd_resolve::ImplKind::TupleTemplate
                        | hd_resolve::ImplKind::UnionTemplate
                ) {
                    ck.in_template = Some(*owner);
                    let st = cx.names.known.structure;
                    for (def, args) in [(st, TyList::EMPTY), (*trait_, *trait_args)] {
                        let tv = pool.intern_ty(&TyData::TraitValue {
                            def,
                            args,
                            bindings: vec![],
                        });
                        ck.add_bound(*self_ty, tv);
                    }
                }
                ck.add_generics(*owner, 0, &o.generics);
            }
            ItemData::Trait(_) => {
                let p = pool.intern_ty(&TyData::Param(ParamRef {
                    owner: *owner,
                    index: 0,
                }));
                ck.self_ty = Some(p);
                // `Self` is bound by the trait over its own parameters, so
                // `Self::Assoc` of a generic trait is the projection a
                // call of a sibling method returns.
                let own: Vec<Ty> = o
                    .generics
                    .iter()
                    .enumerate()
                    .map(|(i, g)| {
                        let index = u16::try_from(i + 1).unwrap_or(u16::MAX);
                        pool.generic_param(*owner, index, g.row)
                    })
                    .collect();
                let tv = pool.intern_ty(&TyData::TraitValue {
                    def: *owner,
                    args: pool.list(&own),
                    bindings: vec![],
                });
                ck.add_bound(p, tv);
                // The trait's own parameters, by name, with their bounds.
                ck.add_generics(*owner, 1, &o.generics);
            }
            // ruled out: hd_resolve gives a method an impl or a trait as
            // its owner (`ItemData::Method::owner`).
            ItemData::Fn(..)
            | ItemData::Struct(..)
            | ItemData::Enum { .. }
            | ItemData::Method { .. }
            | ItemData::AssocType { .. }
            | ItemData::Alias { .. }
            | ItemData::Newtype(..)
            | ItemData::Binding(_)
            | ItemData::Builtin(_) => {}
        }
    }
    let gs = match it.sig() {
        Some(sig) => sig.generics.clone(),
        None => it.generics.clone(),
    };
    ck.add_generics(env, 0, &gs);
    ck.next_gen = u16::try_from(gs.len()).unwrap_or(u16::MAX);
    // The body relies on the method's `where` bounds (`trait.where.body`).
    for &(p, b) in it.sig().map_or(&[][..], |sig| &sig.wheres) {
        ck.add_bound(p, b);
    }
    ck
}

/// How [`walk_supertraits`] fills each supertrait's arguments.
#[derive(Clone, Copy)]
pub(crate) enum Fill {
    /// Not at all: a visit that reads only the trait sees
    /// `TyList::EMPTY`, and no step substitutes.
    No,
    /// From the child's arguments, each step's `Self` replaced by the
    /// given type, or kept as the root's `Self` with `None`
    /// (`trait.dyn.widen`).
    Args(Option<Ty>),
}

/// Visits `root[args]` and its transitive supertraits depth first in
/// declared order, as an environment is elaborated (`crates/hd_check/DESIGN.md`
/// (trait solver) §4.2), each trait once, until `visit` returns a value.
/// The resolver cuts every supertrait cycle (`trait.super.acyclic`), so the
/// walk needs no depth limit; a trait reached again is skipped, as what a
/// visit decides depends on the trait alone, which keeps a diamond linear.
/// Cost: one visit and, with [`Fill::Args`], one substitution per
/// supertrait edge of the reached traits.
pub(crate) fn walk_supertraits<R>(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    (root, args): (DefId, TyList),
    fill: Fill,
    mut visit: impl FnMut(DefId, TyList, &hd_resolve::TraitData) -> Option<R>,
) -> Option<R> {
    let mut seen: HashSet<DefId> = HashSet::default();
    let mut stack = vec![(root, args)];
    while let Some((def, args)) = stack.pop() {
        if !seen.insert(def) {
            continue;
        }
        let Some(ItemData::Trait(t)) = lookup.item(def).map(|i| &i.data) else {
            continue;
        };
        if let Some(r) = visit(def, args, t) {
            return Some(r);
        }
        let known = pool.list_items(args);
        for s in t.supers.iter().rev() {
            let s = match fill {
                Fill::No => *s,
                Fill::Args(self_ty) => pool.subst_trait_params(*s, def, self_ty, known),
            };
            if let TyData::TraitValue {
                def: d, args: a, ..
            } = pool.get(s)
                && !seen.contains(&d)
            {
                stack.push((
                    d,
                    if matches!(fill, Fill::No) {
                        TyList::EMPTY
                    } else {
                        a
                    },
                ));
            }
        }
    }
    None
}

/// Whether clause `i`'s binding of the associated type `name` fixes the
/// projection `trait_[args]::name` on the clause's self type: both reach
/// the trait that declares `name` at the same arguments
/// (`trait.binding.once`), so `Add[T]::Out` and `Add[Complex[T]]::Out` on
/// one parameter are two projections, each with its own binding. A
/// projection whose declaring arguments are implicit (`Self::Out` inside
/// its trait), or a clause or projection whose arguments are still open
/// (an opaque result's `impl Add[T]` with `T` a literal), takes the
/// binding as the inference may make the two equal. Cost: a
/// supertrait walk from the projection's trait and one from the clause's.
pub(crate) fn clause_fixes(
    (lookup, names, pool): (&Lookup<'_>, &Names<'_>, hd_types::Types<'_>),
    env: &ParamEnv,
    i: u32,
    (trait_, args): (DefId, TyList),
    name: &str,
) -> bool {
    let i = i as usize;
    let self_ty = env.clause_self()[i];
    let declaring = |root: (DefId, TyList)| {
        walk_supertraits(
            lookup,
            pool,
            root,
            Fill::Args(Some(self_ty)),
            |def, a, t| {
                t.assoc
                    .iter()
                    .any(|(s, _)| names.text(*s) == name)
                    .then_some((def, a))
            },
        )
    };
    let Some((def, wanted)) = declaring((trait_, args)) else {
        return true;
    };
    let arity = lookup.item(def).map_or(0, |it| it.generics.len());
    let open = |a: TyList| pool.list_items(a).iter().any(|&t| pool.has_infer(t));
    if pool.list_items(wanted).len() < arity || open(wanted) {
        return true;
    }
    let clause = (env.clause_trait()[i], env.clause_args()[i]);
    declaring(clause).is_none_or(|found| found == (def, wanted) || open(found.1))
}

/// Whether trait `a` has `b` among its transitive supertraits.
pub(crate) fn trait_extends(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    a: DefId,
    b: DefId,
) -> bool {
    a != b
        && walk_supertraits(lookup, pool, (a, TyList::EMPTY), Fill::No, |d, _, _| {
            (d == b).then_some(())
        })
        .is_some()
}

/// The arguments `self_ty`, a `trait_[args]` value, has for `target`: its
/// own when `target` is `trait_`, else those of the first transitive
/// supertrait `target` found depth first in declared order, each step's
/// parameters filled from its child's. With `self_ty` `None` no `Self` is
/// filled (`trait.dyn.widen`), as `fill_trait_args` fills them. `None` when
/// `target` is neither.
pub(crate) fn supertrait_args(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    (trait_, args): (DefId, TyList),
    self_ty: Option<Ty>,
    target: DefId,
) -> Option<TyList> {
    if trait_ == target {
        return Some(args);
    }
    walk_supertraits(
        lookup,
        pool,
        (trait_, args),
        Fill::Args(self_ty),
        |d, a, _| (d == target).then_some(a),
    )
}

/// Whether `key` may not be a requirement key: `Inspectable` itself, or a
/// trait with it among its supertraits (`req.key.inspectable`).
pub(crate) fn is_inspectable_key(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    inspectable: DefId,
    key: Ty,
) -> bool {
    let TyData::TraitValue { def, .. } = pool.get(key) else {
        return false;
    };
    inspectable != DefId::NONE
        && (def == inspectable || trait_extends(lookup, pool, def, inspectable))
}

/// Elaborates one declared bound into an environment (`crates/hd_check/DESIGN.md` (trait solver)
/// §2.3, §4.2): the clause, a defaulted trait argument left out filled
/// in, then its supertraits, depth first in declared order, each trait
/// reference once. `Copy` is among them only when written or implied by
/// a supertrait (`ref.copy.trait.explicit`). Bodies and header checks build their environments with it. The bounds of
/// the trait's associated types wait for a use of their projection
/// ([`add_projection_bounds`]). Cost: one hash probe per clause, and a
/// clause per trait the bound reaches.
pub(crate) fn add_bound(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    env: &mut ParamEnv,
    (self_ty, bound): (Ty, Ty),
) {
    // A bound that names no trait, already reported, is a clause on no
    // trait: the parameter satisfies every trait (`implements`).
    if bound == Ty::POISON {
        if env.push(self_ty, DefId::NONE, hd_types::TyList::EMPTY, Vec::new()) {
            crate::work::env_clause();
        }
        return;
    }
    let TyData::TraitValue {
        def,
        args,
        bindings,
    } = pool.get(bound)
    else {
        return;
    };
    // Headers carry their defaults filled; a bound the checker forms
    // itself is filled the same way, so the clause matches its goals.
    let args = match lookup.item(def) {
        Some(it) => hd_resolve::fill_trait_args(pool, def, &it.generics, args, Some(self_ty)),
        None => args,
    };
    if !env.push(self_ty, def, args, bindings) {
        return;
    }
    crate::work::env_clause();
    if let Some(ItemData::Trait(t)) = lookup.item(def).map(|i| &i.data) {
        let known = pool.list_items(args);
        for s in &t.supers {
            let s = pool.subst_trait_params(*s, def, Some(self_ty), known);
            add_bound(lookup, pool, env, (self_ty, s));
        }
    }
}

/// Each associated type's declared bounds hold for its projection
/// (`trait.assoc.bound-use`): under `I < Iterable[T]`, the clause
/// `I::IntoIter < Iterator[T]`. Added on demand for every projection
/// inside `t`, its self type first, so `I::Next::Next < Walk` follows
/// from `type Next < Walk` at any depth. Each projection is elaborated
/// once per environment. Whether a clause was added.
///
/// Cost: a walk of `t`'s nodes that hold a projection, one hash probe
/// per projection met, and the clauses of a projection's bounds the first
/// time it is met.
pub(crate) fn add_projection_bounds(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    env: &mut ParamEnv,
    t: Ty,
) -> bool {
    if !pool.has_assoc(t) {
        return false;
    }
    let before = env.changes();
    projection_bounds_in(lookup, pool, env, t);
    env.changes() != before
}

fn projection_bounds_in(lookup: &Lookup<'_>, pool: hd_types::Types<'_>, env: &mut ParamEnv, t: Ty) {
    if !pool.has_assoc(t) {
        return;
    }
    let mut children = Vec::new();
    hd_base::stack::all((t, false), |(t, finish), stack| {
        if finish {
            projection_bounds_one(lookup, pool, env, t);
            env.projection_scan_done(t);
        } else if pool.has_assoc(t) && env.projection_scan_enter(t) {
            hd_types::work::type_node();
            stack.push((t, true));
            children.clear();
            pool.children(t, &mut children);
            for &child in children.iter().rev().filter(|&&c| pool.has_assoc(c)) {
                env.projection_scan_child(child, t);
                stack.push((child, false));
            }
        }
        true
    });
}

fn projection_bounds_one(
    lookup: &Lookup<'_>,
    pool: hd_types::Types<'_>,
    env: &mut ParamEnv,
    t: Ty,
) {
    let TyData::Assoc {
        assoc,
        trait_,
        self_ty,
        args,
    } = pool.get(t)
    else {
        return;
    };
    if env.elaborated(t) {
        return;
    }
    // The clause the projection names its trait through: a declared
    // bound, a supertrait it reaches, or a projection's own bound,
    // elaborated just above as one of its children. Without it nothing
    // is recorded, so an opaque type's bounds added later still count.
    // `Self::D` in a generic trait leaves the trait's arguments implicit:
    // they are its clause's, as `Ck::normalize` reads them.
    let n_trait = lookup.item(trait_).map_or(0, |i| i.generics.len());
    let args = if pool.list_items(args).len() < n_trait {
        if let Some(i) = env.first_clause(self_ty, trait_) {
            env.clause_args()[i as usize]
        } else {
            env.projection_scan_wait(t, self_ty, trait_, None);
            return;
        }
    } else if env.contains(self_ty, trait_, args) {
        args
    } else {
        env.projection_scan_wait(t, self_ty, trait_, Some(args));
        return;
    };
    if let Some(ItemData::AssocType { bounds, .. }) = lookup.item(assoc).map(|i| &i.data) {
        let known = pool.list_items(args);
        for b in bounds {
            let b = pool.subst_trait_params(*b, trait_, Some(self_ty), known);
            add_bound(lookup, pool, env, (t, b));
        }
    }
    env.mark_elaborated(t);
}

/// Checks one function body and returns its TIR.
pub fn check_fn(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    check_fn_in(cx, def, node, diags, None)
}

/// Checks another configured body against the result type and row inferred
/// for its pair's canonical body. Written parts pass `None` and continue to
/// come from the shared interface signature.
pub fn check_fn_with_inferred(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    inferred_ret: Option<Ty>,
    inferred_row: Option<RowId>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    check_fn_body_as(
        cx,
        def,
        node,
        diags,
        (None, None),
        Infer::default(),
        Some((inferred_ret, inferred_row)),
    )
    .map(|(b, ..)| b)
}

/// Checks one function body, a template's method at a derivation opt-in
/// when `opt_in` is given: the opt-in's parameters and their bounds join
/// the environment, and the members' obligations are checked at the end.
pub(crate) fn check_fn_in(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
    opt_in: Option<&crate::derive::OptIn>,
) -> StageResult<Body> {
    check_fn_body(cx, def, node, diags, (opt_in, None), Infer::default()).map(|(b, ..)| b)
}

/// Checks a tuple template's method for the template's plan: the member
/// steps of its `walk`, `describe` and `build` calls go to `sink`
/// (`crates/hd_check/DESIGN.md` (trait solver) §3.9). Diagnostics go to `diags`.
pub fn check_tuple_template_method(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
    sink: &std::cell::RefCell<Vec<hd_types::solver::MemberStep>>,
) -> StageResult<()> {
    check_fn_body(cx, def, node, diags, (None, Some(sink)), Infer::default()).map(|_| ())
}

/// What a body checks for its declaration: an omitted result type, an
/// omitted row.
#[derive(Clone, Copy, Default)]
pub(crate) struct Infer {
    pub ret: bool,
    pub row: bool,
    pub budget: Option<u64>,
}

/// Checks one function body and returns its TIR, its result type and its
/// row facts. With `infer.ret`, the written result is omitted: the result
/// is a join variable, so the final value and every `return` operand take
/// their least common type (`fn.decl.result-inferred.common`). With
/// `infer.row`, the row is omitted: the body's bottom frame takes every
/// key it uses (`req.row.omitted.inferred-private`). A body that runs out
/// of fuel is poisoned, its result too (`too_complex`).
pub(crate) fn check_fn_body(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
    hooks: (
        Option<&crate::derive::OptIn>,
        Option<&std::cell::RefCell<Vec<hd_types::solver::MemberStep>>>,
    ),
    infer: Infer,
) -> StageResult<(Body, Ty, crate::results::RowFacts)> {
    check_fn_body_as(cx, def, node, diags, hooks, infer, None)
}

fn check_fn_body_as(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
    hooks: (
        Option<&crate::derive::OptIn>,
        Option<&std::cell::RefCell<Vec<hd_types::solver::MemberStep>>>,
    ),
    infer: Infer,
    inferred: Option<(Option<Ty>, Option<RowId>)>,
) -> StageResult<(Body, Ty, crate::results::RowFacts)> {
    // A `pub` callable without its result type is checked as an omitted
    // private result is, so its report names the type (`unstated_result`).
    let unstated = cx.src.is_pub(node) && Src::type_child(node).is_none();
    let infer = Infer {
        ret: infer.ret || unstated,
        ..infer
    };
    let result = fn_body_steps(cx, def, node, diags, hooks, infer, inferred);
    crate::work::item_body(cx, def, node.index(), || {
        let budget = infer.budget.unwrap_or(cx.fuel);
        match &result {
            Ok((_, _, facts)) => budget - facts.fuel_left.unwrap_or(budget),
            Err(e) if is_out_of_fuel(e) => budget,
            Err(_) => 0,
        }
    });
    match result {
        Err(e) if is_out_of_fuel(&e) => {
            let body = fn_too_complex(cx, def, node, diags)?;
            Ok((
                body,
                Ty::POISON,
                crate::results::RowFacts {
                    fuel_left: Some(0),
                    ..crate::results::RowFacts::default()
                },
            ))
        }
        r => r,
    }
}

/// The input of source-function checking, after body selection. The driver
/// and derivation checker select a resolved callable with a source block;
/// keep those facts together instead of asserting them at each use.
pub(crate) struct SourceFunction<'i, 't> {
    pub(crate) item: &'i Item,
    pub(crate) sig: &'i FnSig,
    pub(crate) body: NodeRef<'t>,
}

impl<'i, 't> SourceFunction<'i, 't> {
    pub(crate) fn new(item: Option<&'i Item>, node: NodeRef<'t>) -> StageResult<Self> {
        let callable = item.and_then(|item| item.sig().map(|sig| (item, sig)));
        match (callable, Src::child(node, SyntaxKind::Block)) {
            (Some((item, sig)), Some(body)) => Ok(Self { item, sig, body }),
            _ => Err(NotImplemented::bug(
                Stage::Body,
                "selected source function: a resolved callable header and a block are required",
            )),
        }
    }
}

fn fn_body_steps(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
    (opt_in, plan_sink): (
        Option<&crate::derive::OptIn>,
        Option<&std::cell::RefCell<Vec<hd_types::solver::MemberStep>>>,
    ),
    infer: Infer,
    inferred: Option<(Option<Ty>, Option<RowId>)>,
) -> StageResult<(Body, Ty, crate::results::RowFacts)> {
    let SourceFunction { item, sig, body } = SourceFunction::new(cx.lookup.item(def), node)?;
    let mut sig = sig.clone();
    if let Some((ret, row)) = inferred {
        if let Some(ret) = ret {
            sig.ret = ret;
        }
        if let Some(row) = row {
            sig.row = row;
        }
    }
    let local = hd_types::LocalPool::new();
    let mut ck = new_ck(
        cx,
        &local,
        def,
        def,
        BodyKind::Fn,
        (sig.ret, sig.row),
        diags,
    );
    if let Some(params) = Src::child(node, SyntaxKind::GenericParameterList) {
        ck.generic_sources.push(crate::local::GenericSource {
            owner: def,
            first: 0,
            params: params
                .children()
                .filter(|n| {
                    matches!(
                        n.kind(),
                        SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
                    )
                })
                .map(NodeRef::index)
                .collect(),
        });
    }
    ck.auto_closing_function = item.fn_attrs().is_some_and(|a| a.auto_closing);
    if let Some(budget) = infer.budget {
        ck.fuel = Fuel::new(budget);
    }
    if let Some(o) = opt_in {
        ck.enter_opt_in(o);
    }
    ck.plan_sink = plan_sink;
    if infer.row {
        ck.rows[0] = RowFrame::Inferred {
            used: hd_types::RowData::default(),
            edges: Vec::new(),
        };
    }
    // A local impl's method, or a local trait's default, sees what is in
    // scope where it is written (`trait.impl.local.lookup`).
    ck.move_to(cx.src.span(node).lo);
    ck.check_impl_method(def, node)?;
    ck.check_literal_marker(def, node);
    ck.check_row_patterns(&sig, node);
    ck.suspends = vec![sig.suspends];
    let blk = ck.b.open_block();
    // Projections in the signature normalize under the bounds, so
    // `I::Item` and `T` are one type under `I < Supplier[Item = T]`
    // (`trait.binding.interchangeable`).
    ck.declared_tys.insert(sig.ret);
    let mut parameter_nodes = Src::child(node, SyntaxKind::ParameterList)
        .into_iter()
        .flat_map(hd_syntax::NodeRef::children)
        .filter(|parameter| parameter.kind() == SyntaxKind::Parameter);
    for (k, (name, ty)) in sig.params.clone().into_iter().enumerate() {
        let ty = ck.norm_ty(ty);
        ck.declared_tys.insert(ty);
        ck.header_tys.push(ty);
        let l = ck.b.local(ty, name, local_flags::PARAM, node.index());
        if let Some(parameter) = parameter_nodes.next() {
            ck.parameter_cause(l, ty, parameter.index());
        }
        ck.scopes.base_mut().insert(name, l);
        if let Some(c) = sig.crossing.iter().find(|c| usize::from(c.param) == k) {
            ck.crossing_params.push((l, c.marker));
        }
    }
    if !infer.ret {
        let ret = ck.norm_ty(sig.ret);
        ck.header_tys.push(ret);
    }
    // `fn.caller.site-argument`: the call site's record, after the written
    // parameters, when the function reads it.
    if item.fn_attrs().is_some_and(hd_resolve::FnAttrs::takes_site) {
        let name = cx.names.syms.intern(crate::caller::SITE);
        let l =
            ck.b.local(Ty::STRING, name, local_flags::PARAM, node.index());
        ck.scopes.base_mut().insert(name, l);
    }
    ck.mark_mut_params(node);
    ck.fn_body = Some(body.index());
    ck.result_omitted = Src::type_child(node).is_none();
    ck.written_row = Src::child(node, SyntaxKind::RequirementRow).map(NodeRef::index);
    // `types.lct.sites`: an omitted result type joins the final value and
    // the `return` operands, and widens in place when an optional one
    // follows plain ones (`join_site`).
    let (tail, ret) = if ck.pool().has_opaque(sig.ret) {
        let before = ck.opaque_rets.len();
        let ret = ck.open_opaque_return(sig.ret);
        let occurrences = before..ck.opaque_rets.len();
        *ck.rets.base_mut() = ret;
        let (tail, _) = ck.fn_block(def, node, body, Some(ret))?;
        ck.check_opaque_occurrences(occurrences, node)?;
        (tail, ret)
    } else {
        let want = (!infer.ret).then(|| ck.norm_ty(sig.ret));
        // `module.remote.r2.wrap`: a remote implementation's body checks
        // against its written `Result[V, E]` and returns the public one.
        ck.public_ret = want.and_then(|raw| crate::remote::public_result(cx, ck.pool(), def, raw));
        let (tail, ret) = ck.join_site(want, |ck, ret| {
            *ck.rets.base_mut() = ret;
            crate::results::live_result(cx, node.index(), ret);
            let (tail, _) = ck.fn_block(def, node, body, Some(ret))?;
            ck.finish_tries(ret)?;
            Ok((tail, ret))
        })?;
        let tail = tail.map(|t| ck.public_exit(t, ret, body));
        (tail, ck.public_ret.unwrap_or(ret))
    };
    let root = ck.b.close_block(blk, tail, ret, body.index());
    ck.finish_with(root, ret, Some(node))
}

impl Ck<'_, '_> {
    /// The body `body` of the function `def`, declared by `node`: a step
    /// function's as its step (`annot.step.body`), any other as written.
    fn fn_block(
        &mut self,
        def: DefId,
        node: NodeRef<'_>,
        body: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Option<Ref>, Ty)> {
        if self
            .cx
            .lookup
            .item(def)
            .and_then(Item::call)
            .is_some_and(|c| c.step)
        {
            self.step_body(def, node, body, want)
        } else {
            self.block_value(body, want)
        }
    }
}

/// The `DefId` of a default body: the declaration's path plus the field or
/// parameter name (`crates/hd_tir/DESIGN.md` "Default calls").
#[must_use]
pub fn default_body_def(names: &Names<'_>, owner: DefId, name: &str) -> DefId {
    names.member(owner, hd_intern::PathKind::Hidden, name)
}

/// The resolved slot and parameter visibility of one default expression.
/// Field defaults have empty slices; parameter defaults see earlier values
/// while their own and later names are not yet visible.
#[derive(Clone, Copy)]
pub struct DefaultInput<'a> {
    pub slot: (Symbol, Ty),
    pub earlier: &'a [(Symbol, Ty)],
    pub later: &'a [(Symbol, Ty)],
}

/// Checks one default expression as a body of kind `Default`
/// (`crates/hd_check/DESIGN.md` (type checking) §1.7): a struct field's (no parameters) or a function
/// parameter's (the earlier parameters are its parameters). A default
/// that runs out of fuel is poisoned (`too_complex`).
pub fn check_default(
    cx: &BodyCx<'_>,
    owner: DefId,
    input: DefaultInput<'_>,
    expr: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    match default_steps(cx, owner, input, expr, diags) {
        Err(e) if is_out_of_fuel(&e) => {
            let def = default_body_def(&cx.names, owner, cx.names.text(input.slot.0));
            too_complex(cx, (def, BodyKind::Default), expr, diags)
        }
        r => r,
    }
}

fn default_steps(
    cx: &BodyCx<'_>,
    owner: DefId,
    input: DefaultInput<'_>,
    expr: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    let (name, ty) = input.slot;
    let def = default_body_def(&cx.names, owner, cx.names.text(name));
    let local = hd_types::LocalPool::new();
    let mut ck = new_ck(
        cx,
        &local,
        owner,
        def,
        BodyKind::Default,
        (ty, RowId::EMPTY),
        diags,
    );
    // A default is looked up where it is written (`trait.impl.local.lookup`).
    ck.move_to(cx.src.span(expr).lo);
    ck.default_row = Some(false);
    let blk = ck.b.open_block();
    for &(n, t) in input.earlier {
        let l = ck.b.local(t, n, local_flags::PARAM, expr.index());
        ck.scopes.base_mut().insert(n, l);
    }
    // The parameter itself and the later ones are named but not visible
    // (`fn.default.later-parameter`).
    for &(n, t) in input.later {
        let l = ck.b.local(t, n, local_flags::NOT_YET, expr.index());
        ck.scopes.base_mut().insert(n, l);
    }
    let (r, t) = ck.expr(expr, Some(ty))?;
    let r = ck.coerce(r, t, ty, expr, "default", ExpectPosition::General);
    let root = ck.b.close_block(blk, Some(r), ty, expr.index());
    ck.finish(root)
}

impl<'c> Ck<'_, 'c> {
    /// The types this body sees: the run's pool and the body's local pool.
    pub(crate) fn pool(&self) -> hd_types::Types<'c> {
        hd_types::Types::with_local(self.cx.names.pool, self.local)
    }

    /// The local impls not in scope at `at` (`trait.impl.local.lookup`).
    pub(crate) fn unseen(&self) -> hd_types::lookup::Unseen<'c> {
        let locals = self.cx.locals;
        hd_types::lookup::Unseen {
            extents: locals.has_impls().then(|| locals.impl_extents()),
            at: self.at,
        }
    }
}

impl Ck<'_, '_> {
    pub(crate) fn charge(&mut self) -> StageResult<()> {
        if self.fuel.charge(1) {
            Ok(())
        } else {
            out_of_fuel()
        }
    }

    pub(crate) fn err(&mut self, code: Code, n: NodeRef<'_>, msg: &str) {
        let span = self.cx.src.span(n);
        self.diags.error(code, span, msg);
    }

    /// Attaches to the diagnostic pushed last the exact fix-it `title`
    /// that inserts `text` at byte `at` of this file.
    pub(crate) fn insert_fix(&mut self, title: &str, at: u32, text: &str) {
        let file = self.cx.src.file;
        let span = hd_base::Span {
            file,
            lo: at,
            hi: at,
        };
        self.diags
            .add_fix(title, hd_diag::FixSafety::Exact, &[(span, text)]);
    }

    /// `trait-resolution-depth` once per use, a span: a type past a depth
    /// limit fails each proof and each projection that reaches it, and
    /// the first of them tells the cause. A projection chain of n
    /// bindings needs a proof n deep, so the two come together.
    /// Cost: one set lookup, on an error only.
    pub(crate) fn depth_err(&mut self, span: Span, msg: &str) {
        if self.depth_at.insert((span.lo, span.hi)) {
            self.log_undo(crate::trial::BodyUndo::DepthAt(span.lo, span.hi));
            self.diags.error(Code::TraitResolutionDepth, span, msg);
        }
    }

    /// `t` as a message names it. A literal inside a larger type shows the
    /// type its class defaults to (`types.literal.local.default`), so
    /// `collect(1)` against a pair finds `(usize)`, not `(?)`; the
    /// literal stays open.
    pub(crate) fn show(&self, t: Ty) -> String {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        match pool.get(t) {
            TyData::Infer(_) => match self.infer.kind_of(pool, t) {
                Some(VarKind::IntLit | VarKind::SignedIntLit) => "an integer literal".into(),
                Some(VarKind::FloatLit) => "a floating-point literal".into(),
                _ => "{unknown}".into(),
            },
            _ if pool.has_infer(t) => {
                let shown = pool.map_children(t, &mut LiteralDefaults(self));
                hd_resolve::show_ty_in(&self.cx.names, pool, shown)
            }
            _ => hd_resolve::show_ty_in(&self.cx.names, pool, t),
        }
    }

    /// The expected and the found type as a mismatch shows them. Two types
    /// that differ only in a function type's row would read the same, so
    /// they show their rows.
    /// Where two function types that print alike differ: the found
    /// result borrows from an input, and the expected one, whose map no
    /// lifetime mark shows, permits none (`fn.type.lifetime.subtype.error`).
    fn fn_deps_note(&self, got: hd_types::FnDeps) -> Option<String> {
        let (ins, outs) = self.pool().deps_of(got)?;
        let o = outs.iter().find(|&&o| o != 0)?;
        let k = ins.iter().position(|x| x == o)?;
        Some(format!(
            "; result borrows from input {}; change the result lifetime annotation",
            k + 1
        ))
    }

    pub(crate) fn show_pair(&self, want: Ty, got: Ty) -> (String, String) {
        let (w, g) = (self.show(want), self.show(got));
        let pool = self.pool();
        let with_rows = w == g;
        let (w, g) = if with_rows {
            let rows =
                |t| hd_resolve::show_ty_rows_in(&self.cx.names, pool, self.infer.resolve(pool, t));
            (rows(want), rows(got))
        } else {
            (w, g)
        };
        if w.trim_start_matches("mut ") == g.trim_start_matches("mut ") {
            let qualified = |t| {
                hd_resolve::iface::show_ty_diagnostic_in(
                    &self.cx.names,
                    pool,
                    self.infer.resolve(pool, t),
                    with_rows,
                )
            };
            let (qw, qg) = (qualified(want), qualified(got));
            // A view of the same item still has the same qualified name.
            if qw.trim_start_matches("mut ") != qg.trim_start_matches("mut ") {
                return (qw, qg);
            }
            // Homonymous owners/types still need distinct paths. There are
            // exactly two qualified forms, never a retry/fixpoint over types.
            let full = |t| {
                hd_resolve::iface::show_ty_qualified_in(
                    &self.cx.names,
                    pool,
                    self.infer.resolve(pool, t),
                    with_rows,
                )
            };
            let (qw, qg) = (full(want), full(got));
            if qw.trim_start_matches("mut ") != qg.trim_start_matches("mut ") {
                return (qw, qg);
            }
        }
        (w, g)
    }

    /// The current body's indexed root, or a definition-site query shared
    /// with the other bodies. Neither path scans instructions.
    fn closure_source(&self, ty: Ty) -> Option<crate::closure_sources::ClosureSource> {
        let pool = self.pool();
        let TyData::Closure { item, sub, .. } = pool.get(self.infer.shallow(pool, ty)) else {
            return None;
        };
        let body = self.b.body();
        if item == body.item {
            let root = Ref(*body.sub_root.get(sub as usize)?).as_inst()?;
            let node = self.cx.src.parse.tree.node(*body.syn.get(root.0 as usize)?);
            crate::closure_sources::ClosureSource::new(&self.cx.src, self.cx.file_name, node)
        } else {
            self.cx.closure_sources.lookup(item, sub)
        }
    }

    /// A local receiving an assignment may be annotated even when the
    /// first closure was returned anonymously by another function.
    fn assigned_closure_binding(&mut self, value: NodeRef<'_>) -> Option<String> {
        let tree = &self.cx.src.parse.tree;
        let assignment = tree.node(tree.parent(value.index())?);
        if assignment.kind() != SyntaxKind::AssignmentStmt {
            return None;
        }
        let [lhs, rhs] = assignment.parts();
        if rhs.index() != value.index() || lhs.kind() != SyntaxKind::NameExpr {
            return None;
        }
        let name = self.sym_of(lhs);
        let (local, _) = self.find_local(name)?;
        let syn = self.b.body().local_syn[local.idx()];
        if syn == hd_base::NodeIdx::NONE {
            return None;
        }
        let binding = tree.node(tree.parent(syn)?);
        if !matches!(
            binding.kind(),
            SyntaxKind::BindingExpr | SyntaxKind::LetStmt
        ) {
            return None;
        }
        let (_, annot, _) = crate::pat::binding_parts(binding);
        annot.is_none().then(|| self.cx.names.text(name).to_owned())
    }

    pub(crate) fn closure_mismatch_error(
        &mut self,
        want: Ty,
        got: Ty,
        at: NodeRef<'_>,
        generic: Option<Symbol>,
    ) -> bool {
        self.report_closure_mismatch(want, got, at, generic)
            .is_some()
    }

    fn report_closure_mismatch(
        &mut self,
        want: Ty,
        got: Ty,
        at: NodeRef<'_>,
        generic: Option<Symbol>,
    ) -> Option<()> {
        let expected = self.closure_source(want)?;
        let literal = self.closure_source(got).or_else(|| {
            let mut value = at;
            loop {
                match value.kind() {
                    SyntaxKind::ClosureExpr => {
                        return crate::closure_sources::ClosureSource::new(
                            &self.cx.src,
                            self.cx.file_name,
                            value,
                        );
                    }
                    SyntaxKind::Argument
                    | SyntaxKind::NamedArgument
                    | SyntaxKind::DataFieldInit
                    | SyntaxKind::ParenExpr => value = value.children().next()?,
                    _ => return None,
                }
            }
        });
        let Some(found) = literal else {
            return self.report_closure_binding_mismatch(want, got, at, generic);
        };
        if expected.span == found.span {
            return None;
        }
        let cause = generic.map_or_else(
            || "two different closures have distinct types".to_owned(),
            |name| format!("two different closures for one type parameter `{}`; each closure has its own type", self.cx.names.text(name)),
        );
        let message = format!(
            "{cause} (the first at {}, this one at {})",
            expected.location, found.location
        );
        let signature = self.show(self.fn_view(self.resolved(want)));
        // `fn.closure.type.distinct.fix`: a binding the first closure
        // initializes takes the signature both closures coerce to.
        let binding = if generic.is_none() {
            expected
                .binding
                .or_else(|| self.assigned_closure_binding(at))
        } else {
            None
        };
        self.err(Code::TypeMismatch, at, &message);
        // Sharing F requires multiple parameter occurrences: choosing which
        // to retype (or splitting F) is a declaration change, not one exact edit.
        let fix = match binding {
            Some(name) => format!(
                "annotate `{name}` with the function type both closures coerce to: `{name}: {signature}`"
            ),
            None => format!(
                "declare the parameter as `{signature}`, or give the second closure its own type parameter"
            ),
        };
        self.diags
            .add_fix(&fix, hd_diag::FixSafety::Suggestion, &[]);
        Some(())
    }

    /// `fn.closure.type.distinct`: a value that is not a closure literal
    /// where a binding's closure type is expected, as `k = f` after
    /// `let mut k = fn(..): ..`, with the fix that annotates the binding.
    fn report_closure_binding_mismatch(
        &mut self,
        want: Ty,
        got: Ty,
        at: NodeRef<'_>,
        generic: Option<Symbol>,
    ) -> Option<()> {
        if generic.is_some() {
            return None;
        }
        let name = self.closure_source(want)?.binding?;
        let signature = self.show(self.fn_view(self.resolved(want)));
        let got_s = self.show(got);
        let message = format!(
            "`{name}` holds a closure, whose type is its own, so it cannot take this {got_s} value"
        );
        self.err(Code::TypeMismatch, at, &message);
        self.diags.add_fix(
            &format!("annotate `{name}` with the function type both values coerce to: `{name}: {signature}`"),
            hd_diag::FixSafety::Suggestion,
            &[],
        );
        Some(())
    }

    /// Unread suspensions are errors even for underscore-prefixed names.
    /// Tooling may request neutral binding/read facts; advice lives outside checking.
    fn finish_bindings(&mut self) -> StageResult<()> {
        let mut mutability = std::mem::take(&mut self.mut_bindings);
        mutability.sort_stable_by(|a, b| a.0.raw().cmp(&b.0.raw()));
        for (l, named) in std::mem::take(&mut self.user_locals) {
            let body = self.b.body_mut();
            let (item, flags, name, at) = (
                body.item,
                body.local_flags[l.idx()],
                body.local_name[l.idx()],
                body.local_syn[l.idx()],
            );
            let read = flags & local_flags::READ != 0;
            let lt = self.b.local_ty(l);
            // flow.unused.must-use: binding a suspension does not lift the obligation.
            if !read && self.is_suspension(lt) {
                let text = self.cx.names.text(name);
                let span = self.cx.src.span(self.cx.src.parse.tree.node(at));
                let msg = format!(
                    "`{text}` binds a {} value that is never read; handle it or write `_ := ...`",
                    self.show(lt)
                );
                self.diags.push(
                    Code::DiscardedMustUseValue,
                    hd_diag::Severity::Error,
                    span,
                    &msg,
                    None,
                );
            }
            if self.cx.source_facts.is_some() {
                let unbound_disposable =
                    !self.using_locals.contains(l) && self.implements_disposal_protocol(lt)?;
                self.tool_facts.bindings.push(crate::comparison::Binding {
                    body: item,
                    local: l,
                    node: at,
                    name: named,
                    read,
                    unbound_disposable,
                    mutability: mutability
                        .binary_search_by_key(&l.raw(), |(local, ..)| local.raw())
                        .ok()
                        .map(|i| {
                            let (_, pattern, kind) = mutability[i];
                            self.binding_mutability(l, pattern, kind)
                        }),
                });
            }
        }
        Ok(())
    }

    /// `cli.lint.unbound-disposable`: a binding of a disposable value
    /// that a `using` or `using!` registration owns is no new owner
    /// (`crate::moves::cleanup`). Only a body with such a binding pays
    /// for the provenance.
    fn settle_unbound_disposables(&mut self, cx: &mut crate::moves::Uses) {
        if self.cx.source_facts.is_none()
            || !self
                .tool_facts
                .bindings
                .iter()
                .any(|f| f.unbound_disposable)
        {
            return;
        }
        let registered = self.registered_locals(cx);
        for fact in &mut self.tool_facts.bindings {
            if registered.get(fact.local.idx()).copied().unwrap_or(false) {
                fact.unbound_disposable = false;
            }
        }
    }

    /// `expr.arith.unary-minus`: `-` on an operand whose type turned out
    /// unsigned once inference finished is a `type-mismatch`.
    fn check_negated_unsigned(&mut self) {
        for (t, at) in std::mem::take(&mut self.neg_nodes) {
            let t = self.resolved(t);
            let pool = self.pool();
            if let TyData::Prim(p) = pool.get(t)
                && p.is_unsigned()
            {
                let node = self.cx.src.parse.tree.node(at);
                let msg = format!("unary `-` does not apply to {}", p.name());
                self.err(Code::TypeMismatch, node, &msg);
            }
        }
    }

    /// Literal constants fit their final type; an expected `f32` rounds
    /// directly from its decimal source (`types.literal.float-expected`).
    fn check_literal_ranges(&mut self) {
        use hd_types::Prim;
        let pool = self.pool();
        for (r, at, negated) in std::mem::take(&mut self.lit_nodes) {
            let Some((t, bits)) = self.b.const_of(r) else {
                continue;
            };
            let TyData::Prim(p) = pool.get(t) else {
                continue;
            };
            let node = self.cx.src.parse.tree.node(at);
            if p.is_float() {
                // `types.literal.float-finite`: the decimal text converts
                // directly to the final width and must stay finite.
                let finite = if p == Prim::F32 {
                    let span = self.cx.src.span(node);
                    let source = self.cx.src.text;
                    let lo = usize::try_from(span.lo).unwrap_or(0).min(source.len());
                    let hi = usize::try_from(span.hi)
                        .unwrap_or(0)
                        .clamp(lo, source.len());
                    float_text_f32(source.get(lo..hi).unwrap_or("")).map_or_else(
                        || f64::from_bits(bits).abs() <= f64::from(f32::MAX),
                        |value| {
                            // Keep the TIR's f64-bit convention, widening
                            // the already rounded f32 exactly. Emission's
                            // demotion then introduces no second rounding.
                            // The bits retain the effective sign through
                            // nested negations and negative zero.
                            let value = f64::from(value).copysign(f64::from_bits(bits));
                            self.b.body_mut().consts[(r.0 & !Ref::CONST_BIT) as usize].1 =
                                value.to_bits();
                            value.is_finite()
                        },
                    )
                } else {
                    f64::from_bits(bits).is_finite()
                };
                if !finite {
                    let msg = format!("floating-point literal is out of range for {}", p.name());
                    self.err(Code::FloatLiteralRange, node, &msg);
                }
                continue;
            }
            // A literal under `-` was negated by the checker: `bits`
            // holds the negated value (`types.literal.negation`).
            let v = bits.cast_signed();
            if negated && p.is_unsigned() {
                let msg = format!("a negated literal does not fit unsigned {}", p.name());
                // A range pattern's bound is outside the subject's type
                // (`flow.match.range.bound-type`).
                let code = if node.kind() == SyntaxKind::RangePattern {
                    Code::IntegerLiteralRange
                } else {
                    Code::TypeMismatch
                };
                self.err(code, node, &msg);
                continue;
            }
            // A decimal integer larger than u64::MAX was clamped to the
            // maximum where parsed, so it is out of range whatever its
            // type resolved to (`types.literal.int-range`).
            if !self.overflow_lits.is_empty() && self.overflow_lits.contains(&r) {
                let msg = format!("integer literal out of range for {}", p.name());
                self.err(Code::IntegerLiteralRange, node, &msg);
                continue;
            }
            let ok = match p {
                Prim::I8 => i8::try_from(v).is_ok(),
                Prim::I16 => i16::try_from(v).is_ok(),
                Prim::I32 => i32::try_from(v).is_ok(),
                // A negated `i64` literal keeps its sign; a plain one
                // above `i64::MAX` wrapped into the negative range.
                Prim::I64 => {
                    if negated {
                        v <= 0
                    } else {
                        v >= 0
                    }
                }
                Prim::U8 => u8::try_from(bits).is_ok(),
                Prim::U16 => u16::try_from(bits).is_ok(),
                Prim::U32 | Prim::Usize => u32::try_from(bits).is_ok(),
                _ => true,
            };
            if !ok {
                let msg = format!("literal {v} does not fit {}", p.name());
                self.err(Code::IntegerLiteralRange, node, &msg);
            }
        }
    }

    /// Declares an item's type parameters with their bounds.
    /// `offset` is the index of the first parameter: a trait's own
    /// parameters follow its `Self`.
    fn add_generics(&mut self, owner: DefId, offset: usize, gs: &[hd_resolve::Generic]) {
        let pool = self.pool();
        for (i, g) in gs.iter().enumerate() {
            let index = u16::try_from(offset + i).unwrap_or(u16::MAX);
            let p = pool.intern_ty(&TyData::Param(ParamRef { owner, index }));
            self.gens.push((g.name, p));
            if let Some(prim) = g.const_type {
                self.const_gens
                    .push((g.name, ParamRef { owner, index }, prim));
            }
            if g.row {
                self.row_gens
                    .push((g.name, hd_types::RowParamRef { owner, index }));
            }
            for b in &g.bounds {
                self.add_bound(p, *b);
            }
        }
    }

    pub(crate) fn check_opaque_result(
        &mut self,
        ret: Ty,
        bound: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let pool = self.pool();
        if matches!(pool.get(self.infer.resolve(pool, ret)), TyData::Infer(_))
            && self.infer.kind_of(pool, ret) == Some(VarKind::General)
        {
            if self.recursive_returns.contains(&ret) {
                self.err(
                    Code::RecursiveValueType,
                    n,
                    "the recursive hidden result has no concrete type",
                );
                return Ok(());
            }
            let _ = self.infer.unify(pool, ret, Ty::NEVER);
        }
        if let TyData::TraitValue {
            def,
            args,
            bindings,
        } = self.pool().get(bound)
        {
            // The public bound checks the hidden body result. It supplies
            // no expected type for its still-open literal classes
            // (types.literal.local.class.open).
            let ret = self.settle_literals_in(ret);
            let args = self.cx.lookup.item(def).map_or(args, |it| {
                hd_resolve::fill_trait_args(pool, def, &it.generics, args, Some(ret))
            });
            let bound = pool.intern_ty(&TyData::TraitValue {
                def,
                args,
                bindings,
            });
            self.require_ref(
                hd_types::solver::TraitRef {
                    trait_: def,
                    self_ty: ret,
                    args,
                },
                n,
            )?;
            self.check_bindings(ret, bound, n)?;
        }
        Ok(())
    }

    /// Adds a bound and, transitively, its supertraits to the environment.
    pub(crate) fn add_bound(&mut self, self_ty: Ty, bound: Ty) {
        add_bound(self.cx.lookup, self.pool(), &mut self.env, (self_ty, bound));
    }

    /// A local by name, innermost first, with its scope depth.
    pub(crate) fn find_local(&self, s: Symbol) -> Option<(LocalId, usize)> {
        self.scopes
            .iter_rev()
            .find_map(|(d, m)| m.get(&s).map(|l| (*l, d)))
    }

    /// Reads a local, capturing it into every open closure it crosses.
    pub(crate) fn read_local(&mut self, l: LocalId, depth: usize, n: NodeRef<'_>) -> (Ref, Ty) {
        // A generic local function is instantiated at each use.
        if self.local_generics.contains_key(&l) {
            return self.local_generic_value(l, &[], n);
        }
        if self.read_local_result(l) || !self.note_read(l, depth, n) {
            return self.poison_value(n);
        }
        // `fn.crossing.parameter.uses`: a crossing parameter is called or
        // passed on whole, never kept.
        if self.crossing_params.iter().any(|&(c, _)| c == l)
            && !self.crossing_uses.contains(&n.index())
        {
            self.err(
                Code::CrossingClosureNotLiteral,
                n,
                "a crossing parameter may only be called, or passed on whole to another crossing parameter",
            );
        }
        let t = self.b.local_ty(l);
        if self.pool().has_poison(t) {
            self.read_poison_name = true;
        }
        let value = self.b.get(l, ReadMode::Use, t, n.index());
        let cause = if self.subs.last().is_some_and(|sub| sub.depth > depth) {
            self.origin_scope_floor
                .and_then(|floor| self.report_origins.local_after(l, floor))
        } else {
            self.report_origins.local(l)
        };
        self.report_origins
            .set_value(value, cause, self.open_trials != 0);
        (value, t)
    }

    /// The checks and marks of a read of local `l`, declared at scope
    /// depth `depth`, without its value: a reference to a place the local
    /// starts reads it this way (`refs.rs`, `make_ref`). The local is
    /// captured into every open closure it crosses. `false` when the read
    /// is an error.
    pub(crate) fn note_read(&mut self, l: LocalId, depth: usize, n: NodeRef<'_>) -> bool {
        // `fn.default.later-parameter`: a default names a parameter at or
        // after its own.
        if self.b.body_mut().local_flags[l.idx()] & local_flags::NOT_YET != 0 {
            let name = self.cx.names.text(self.b.body_mut().local_name[l.idx()]);
            let msg =
                format!("`{name}` is a later parameter, so it is not visible in this default");
            self.err(Code::BindingNotYetVisible, n, &msg);
            return false;
        }
        // `names.definite.reject`: reported once per binding.
        if self.uninit_remove(l) {
            self.err(
                Code::PossiblyUninitializedBinding,
                n,
                "this binding may not have been initialized on every path to here",
            );
        }
        let mut captured = false;
        for s in &self.subs {
            if s.depth > depth {
                self.b.capture(s.mark, l);
                captured = true;
            }
        }
        self.add_flags(l, local_flags::READ);
        if captured {
            self.add_flags(l, local_flags::CAPTURED);
        }
        true
    }

    /// Marks each open closure that local `l`, declared at scope depth
    /// `depth`, crosses as one that changes a capture
    /// (`fn.trait.read-only`).
    pub(crate) fn note_capture_write(&mut self, l: LocalId, depth: usize) {
        for s in &mut self.subs {
            if s.depth > depth && s.writes.is_none() {
                s.writes = Some(l);
            }
        }
    }

    /// [`Self::note_capture_write`] for a local found by its scope.
    pub(crate) fn note_capture_write_of(&mut self, l: LocalId) {
        let depth = self
            .scopes
            .iter_rev()
            .find_map(|(d, m)| m.values().any(|v| *v == l).then_some(d));
        if let Some(depth) = depth {
            self.note_capture_write(l, depth);
        }
    }

    /// Records an assignment to a local, from inside a closure or not.
    pub(crate) fn note_write(&mut self, l: LocalId, depth: usize) {
        self.note_capture_write(l, depth);
        let mut captured = false;
        for s in &self.subs {
            if s.depth > depth {
                self.b.capture(s.mark, l);
                captured = true;
            }
        }
        let flags = self.b.body_mut().local_flags[l.idx()];
        // Parameters arrive initialized: their first write is a mutation,
        // just as a local's first write after its initializer is.
        if captured {
            self.add_flags(l, local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED);
        } else if flags & (local_flags::ASSIGNED | local_flags::PARAM) != 0 {
            self.add_flags(l, local_flags::MUTATED);
        }
        self.add_flags(l, local_flags::ASSIGNED);
    }

    /// Records a checked change of a function's own mutable parameter copy,
    /// or of a pattern binding's copy below a reference (`ref.match.copy`),
    /// when a tool requested facts.
    pub(crate) fn note_param_write(&mut self, l: LocalId, at: hd_base::NodeIdx) {
        if self.cx.source_facts.is_none() {
            return;
        }
        let target = match self.mut_params.iter().find(|(p, _)| *p == l) {
            Some(&(_, parameter)) => self.fn_body.map(|body| (body, parameter)),
            None => self
                .copied_bindings
                .iter()
                .find(|(b, ..)| *b == l)
                .map(|&(_, binding, scope)| (scope, binding)),
        };
        if let Some((body, parameter)) = target {
            self.tool_facts
                .parameter_writes
                .push(crate::comparison::ParameterWrite {
                    body,
                    parameter,
                    write: at,
                });
        }
    }

    pub(crate) fn sym_of(&self, n: NodeRef<'_>) -> Symbol {
        self.cx.src.symbol(self.cx.src.first(n), self.cx.names.syms)
    }

    /// `names.type-param.no-redeclare`: a local value must not reuse an
    /// enclosing type parameter's name.
    pub(crate) fn check_local_name(&mut self, name: Symbol, at: NodeRef<'_>) {
        if self.gens.contains(name) {
            let msg = format!(
                "`{}` is a type parameter in scope",
                self.cx.names.text(name)
            );
            self.err(Code::DuplicateBinding, at, &msg);
        }
    }

    /// Whether the code being checked lies in a `tests:` block.
    pub(crate) fn in_tests_block(&self) -> bool {
        self.cx
            .tests
            .as_ref()
            .is_some_and(|t| t.blocks.iter().any(|b| b.lo <= self.at && self.at < b.hi))
    }

    /// Whether the module being checked is an integration test module:
    /// test code under the test root (`module.test.integration`,
    /// `module.testing.kind-decides`).
    pub(crate) fn in_integration_test(&self) -> bool {
        hd_project::role_of(self.cx.file_name) == hd_project::Role::Test
            && matches!(
                hd_project::Root::of(self.cx.file_name).0,
                hd_project::Root::Test
            )
    }

    /// `module.prelude.no-shadow`: a local value, closure parameter or
    /// top-level binding does not bind a prelude name. The binding still
    /// introduces the name afterwards.
    pub(crate) fn check_prelude_shadow(&mut self, name: Symbol, at: NodeRef<'_>) {
        let text = self.cx.names.text(name);
        // Test prelude names are bound in `tests:` blocks and in whole
        // test modules and integration test files alike.
        let in_test_code = self.in_tests_block()
            || hd_project::role_of(self.cx.file_name) == hd_project::Role::Test;
        let bound = (hd_resolve::is_prelude_name(text)
            && self.cx.scope_at(self.at).bound_from_outside(name))
            || (in_test_code && hd_resolve::is_test_prelude_name(text));
        if bound {
            let msg = format!("`{text}` shadows a prelude name");
            self.err(Code::PreludeNameShadow, at, &msg);
        }
    }

    pub(crate) fn bind_local(&mut self, name: Symbol, t: Ty, at: NodeRef<'_>) -> LocalId {
        self.check_local_name(name, at);
        self.check_prelude_shadow(name, at);
        let l = self.b.local(t, name, local_flags::ASSIGNED, at.index());
        self.scopes.top_mut().insert(name, l);
        self.user_locals.push((l, at.index()));
        l
    }

    /// `T` when `t` is `Option[T]`, which `T?` spells (`types.option.sugar`).
    pub(crate) fn option_arg(&self, t: Ty) -> Option<Ty> {
        self.pool().sole_arg(t, self.cx.names.known.option)
    }

    /// `Option[t]`, which `t?` spells (`types.option.sugar`).
    pub(crate) fn optional(&self, t: Ty) -> Ty {
        self.pool().applied(self.cx.names.known.option, t)
    }

    /// How many optional layers `t` has: `0` for an `i32`, `2` for an
    /// `i32??`. A layer still an unsolved variable ends the count.
    pub(crate) fn option_layers(&self, mut t: Ty) -> usize {
        let pool = self.pool();
        let mut n = 0;
        while let Some(inner) = self.option_arg(self.infer.shallow(pool, t)) {
            n += 1;
            t = inner;
        }
        n
    }

    /// Whether a value of type `got` takes one optional injection into the
    /// optional `want`: `got` has exactly one optional layer fewer, so an
    /// `i32` goes into an `i32?` and an `i32?` into an `i32??`
    /// (`types.assign.optional`, `types.option.nest.accept`). An `i32` is
    /// no injection into an `i32??`, and a value with as many layers as
    /// `want` must match it.
    pub(crate) fn injects_into(&self, got: Ty, want: Ty) -> bool {
        self.option_layers(got) + 1 == self.option_layers(want)
    }

    /// Unifies `got` with `want`, inserting the coercions of
    /// `crates/hd_check/DESIGN.md` (type checking) §4.2 (`never`, `.Some` wrapping, trait values).
    /// `position` flows to `expect`, selecting its error codes.
    /// Stores `v` in local `l`.
    pub(crate) fn set_local(&mut self, l: LocalId, v: Ref, syn: hd_base::NodeIdx) {
        let cause = if self
            .origin_conditional_floor
            .is_some_and(|floor| l.idx() < floor)
        {
            None
        } else {
            self.report_origins.value(v)
        };
        self.report_origins
            .set_local(l, cause, v.0, self.open_trials != 0);
        self.b.set(l, v, syn);
    }

    /// A written formal binding identifies one value independently of other
    /// same-typed parameters. Generated/default inputs without a source stay
    /// unknown. Cost: one existing parameter visit and one origin insertion.
    pub(crate) fn parameter_cause(&mut self, local: LocalId, root: Ty, node: hd_base::NodeIdx) {
        let at = hd_tir::ir::u32_of(self.b.body().len());
        self.report_origins.set_local(
            local,
            Some(crate::report_origins::Cause { node, root }),
            at,
            self.open_trials != 0,
        );
    }

    pub(crate) fn construction_cause(
        &self,
        node: hd_base::NodeIdx,
        root: Ty,
    ) -> crate::report_origins::Cause {
        let node = self
            .initializer_origin
            .filter(|(initializer, _)| *initializer == node)
            .map_or(node, |(_, binding)| binding);
        crate::report_origins::Cause { node, root }
    }

    pub(crate) fn active_receiver_cause(&self) -> Option<crate::report_origins::Cause> {
        let cause = self.report_origins.value(self.receiver_cause_value?)?;
        (Some(cause) == self.receiver_cause).then_some(cause)
    }

    pub(crate) fn inherit_report_cause(&mut self, to: Ref, from: Ref) {
        let cause = self.report_origins.value(from);
        self.report_origins
            .set_value(to, cause, self.open_trials != 0);
    }

    pub(crate) fn coerce(
        &mut self,
        r: Ref,
        got: Ty,
        want: Ty,
        n: NodeRef<'_>,
        what: &str,
        position: ExpectPosition,
    ) -> Ref {
        let out = self.coerce_with_origin(r, got, want, n, what, position);
        self.inherit_report_cause(out, r);
        out
    }

    fn coerce_with_origin(
        &mut self,
        r: Ref,
        got: Ty,
        want: Ty,
        n: NodeRef<'_>,
        what: &str,
        position: ExpectPosition,
    ) -> Ref {
        let pool = self.pool();
        let opaque_return = self.strict_opaque_return(want);
        let got = if opaque_return {
            self.recursive_opaque_return(got)
        } else {
            got
        };
        let target = want;
        let (got, want) = (self.norm_ty(got), self.norm_ty(want));
        let g = self.infer.shallow(pool, got);
        let w = self.infer.shallow(pool, want);
        // `types.never.assignable`: `never` goes into every type, and no
        // ordinary value goes into `never`.
        if g == Ty::NEVER || g == w {
            return r;
        }
        // Equal types once resolved need no coercion: `norm_ty` resolves
        // only the head, and a type known closed is one lookup.
        // `fn.closure.coerce`: a value of a closure's own type goes where
        // its signature's function type is expected, as the same value.
        if let (TyData::Closure { sig, .. }, TyData::Fn { .. }) = (pool.get(g), pool.get(w)) {
            let r = self
                .b
                .coerce(Coercion::ClosureToFn, NONE, r, sig, n.index());
            return self.coerce(r, sig, want, n, what, position);
        }
        if (pool.has_infer(g) || pool.has_infer(w))
            && self.infer.resolve(pool, g) == self.infer.resolve(pool, w)
        {
            return r;
        }
        if self.strict_opaque_slot(target) {
            // A call of this same declaration returns its chosen hidden
            // type. It constrains neither which type that is nor its size.
            if self
                .opaque_rets
                .iter()
                .any(|&(opaque, _, result)| opaque == got && result == target)
            {
                self.recursive_returns.push(target);
                return r;
            }
            let snap = self.infer.snapshot();
            if self.infer.unify(pool, got, want).is_err() {
                self.infer.rollback(snap);
                let (expected, found) = self.show_pair(want, got);
                let msg = format!(
                    "all returns of `impl Trait` need one concrete type: expected {expected}, found {found}"
                );
                self.err(Code::TypeMismatch, n, &msg);
            }
            return r;
        }
        if opaque_return && !self.constrain_opaque_return(got, target, n) {
            return r;
        }
        // `ref.convert.lend`: retain the typed lending edge even though
        // the runtime representation is unchanged. Ownership and result
        // origins need the counted producer and borrowed destination
        // separately, including operands of aggregate constructions.
        if self.lends_by_kind(g, w) {
            if let (Some((from, from_rest)), Some((to, to_rest))) =
                (pool.product_parts(g), pool.product_parts(w))
            {
                // Each field has its own ownership: a borrowed reference
                // must not consume the neighboring owned fields. Project
                // without rewriting the shared aggregate producer.
                let fields: Vec<_> = from.iter().copied().zip(to.iter().copied()).collect();
                // Interned type lists have a u32 length, so every field
                // index and the optional tail index fit that word.
                let mut values = Vec::with_capacity(fields.len());
                let mut index = 0_u32;
                for (from, to) in fields.iter().copied() {
                    let value = self.b.field(r, index, ReadMode::Use, from, n.index());
                    values.push(self.coerce(value, from, to, n, what, position));
                    index += 1;
                }
                let tail = match (from_rest, to_rest) {
                    (Some(from), Some(to)) => {
                        let value = self.b.field(r, index, ReadMode::Use, from, n.index());
                        self.coerce(value, from, to, n, what, position).0
                    }
                    _ => NONE,
                };
                let fields = self.b.refs_record(&values);
                return self.b.emit(Tag::NewTuple, tail, fields, want, n.index());
            }
            if let (
                TyData::Ref { counted: true, .. },
                TyData::Ref {
                    counted: false,
                    inner,
                    mutable,
                },
            ) = (pool.get(g), pool.get(w))
            {
                let place = crate::refs::Place {
                    root: crate::refs::Root::Deref(r, g),
                    path: Vec::new(),
                    ty: inner,
                };
                return self.make_ref(&place, mutable, want, n);
            }
            return self.retype(r, want, n.index());
        }
        if let Some(out) = self.coerce_ref_kind(r, g, w, n, what, (target, position)) {
            return out;
        }
        // A least-common-type site's variable is not a declared type: the
        // value joins the others instead (types.lct).
        let fixed_hint = self
            .joins
            .hint(target)
            .is_some_and(|hint| !pool.has_infer(hint) && hint == w);
        if self.joins.is_site(target) && !fixed_hint {
            return self.join_value(r, got, target, n, what);
        }
        // An open literal class inside a value meets the known type it
        // goes into (`types.literal.local.class.meet`): the same type once
        // the class is decided, with no conversion.
        if pool.has_infer(g)
            && !pool.has_infer(w)
            && !pool.has_infer(hd_types::TyMap::ty(&mut LiteralDefaults(self), g))
        {
            let snapshot = self.infer.snapshot();
            if self.infer.unify(pool, g, w).is_ok() {
                return r;
            }
            self.infer.rollback(snapshot);
        }
        // A readonly container reference may weaken reference permissions
        // in covariant container positions without changing their layout
        // (`ref.convert.readonly-covariant`). Keep unification itself
        // invariant, especially for writable references.
        if matches!(pool.get(g), TyData::Ref { .. })
            && matches!(pool.get(w), TyData::Ref { mutable: false, .. })
        {
            let snapshot = self.infer.snapshot();
            if self.readonly_reference_fits(g, w) {
                return self.b.coerce(Coercion::Weaken, NONE, r, want, n.index());
            }
            self.infer.rollback(snapshot);
        }
        // `&mut T` converts to `&T` (`ref.convert.weaken`), also into an
        // optional; `&T` never converts to `&mut T` (`ref.convert.no-upgrade`).
        let shared_target = |t: Ty| match pool.get(t) {
            TyData::Ref { mutable, .. } => Some(mutable),
            _ => match pool.get(self.infer.shallow(pool, self.option_arg(t)?)) {
                TyData::Ref { mutable, .. } => Some(mutable),
                _ => None,
            },
        };
        if let TyData::Ref {
            inner,
            mutable,
            counted,
        } = pool.get(g)
        {
            match (mutable, shared_target(w)) {
                (true, Some(false)) => {
                    let shared = pool.reference(inner, false, counted);
                    let r = self.b.coerce(Coercion::Weaken, NONE, r, shared, n.index());
                    return self.coerce(r, shared, target, n, what, position);
                }
                (false, Some(true)) => {
                    let (want_s, got_s) = self.show_pair(want, got);
                    let msg = format!(
                        "in {what}: expected {want_s}, found {got_s}; a read-only reference never becomes writable"
                    );
                    self.err(Code::MutableUpgrade, n, &msg);
                    self.mutable_reference_fixes(inner, n);
                    return r;
                }
                // The same mutability, or a target that is no reference:
                // the general coercion below decides.
                (true, Some(true) | None) | (false, Some(false) | None) => {}
            }
        }
        // A conversion to a trait value reference (`trait.dyn.ref.convert`).
        if let Some(to) = self.dyn_ref_of(w)
            && let Some(out) = self.convert_to_dyn_ref(
                r,
                g,
                (to.0, to.1, self.ref_counted(w).unwrap_or(true)),
                n,
                what,
            )
        {
            return out;
        }
        // A variable a generic call solves is not a declared type either:
        // permissions inside it weaken (types.generic.infer.join).
        let joined = matches!(pool.get(want), TyData::Infer(_));
        let strip = |t: Ty| t;
        let (gs, ws) = (strip(g), strip(w));
        // An open literal class is never an optional or a trait value, so
        // it wraps or converts as a known type does.
        let lit = self
            .infer
            .kind_of(pool, gs)
            .and_then(VarKind::literal_default);
        let open = matches!(pool.get(gs), TyData::Infer(_)) && lit.is_none();
        if let Some(inner) = self.option_arg(ws)
            && !open
            && self.injects_into(gs, ws)
        {
            // Convert the payload before the wrap, including a counted
            // reference lent as a local one (`ref.convert.lend`) and a
            // trait value reference (`trait.dyn.ref.convert`).
            let before = self.diags.len();
            let r = self.coerce(r, got, inner, n, what, position);
            self.result_optional_fixes(got, inner, n, before);
            return self.b.coerce(Coercion::WrapSome, NONE, r, want, n.index());
        }
        // A suspending function value weakens to its lowered constructor
        // type, which then meets `want` as any function value does
        // (`fn.type.suspend.weaken`); the reverse is not implicit. A
        // lowered type that cannot fit is reported against the value's
        // own type.
        if let Some(lowered) = self.suspend_ctor(gs, ws)
            && self.can_unify(lowered, ws)
        {
            let r = self
                .b
                .coerce(Coercion::SuspendFnToCtor, NONE, r, lowered, n.index());
            return self.coerce(r, lowered, target, n, what, position);
        }
        // Reference permissions in a function type vary by its input and
        // result positions, rather than by invariant unification (#624).
        // Keep the row fitting below: top-level function rows may widen.
        let snapshot = self.infer.snapshot();
        let variance_view = matches!(
            (pool.get(g), pool.get(w)),
            (TyData::Fn { .. }, TyData::Fn { .. }) | (TyData::Adt(..), TyData::Adt(..))
        ) && self.variance_fits(g, w);
        if !variance_view {
            self.infer.rollback(snapshot);
        }
        let before = self.diags.len();
        if !variance_view {
            self.expect_ty(got, want, n, what, position);
        }
        // A row parameter inside a type argument takes its solution from
        // the argument's nested row, exactly (`types.variance.function`).
        if self.diags.len() == before && !joined {
            self.solve_nested_rows(got, want, 0);
        }
        if self.diags.len() == before && !joined && !self.perm_fits(got, want, true, 0) {
            let (want_s, got_s) = self.show_pair(want, got);
            let msg = format!(
                "in {what}: expected {want_s}, found {got_s}; convert the value explicitly"
            );
            self.err(Code::TypeMismatch, n, &msg);
        }
        // A function value fits a wider row (`req.row.subsume`); an open
        // row variable takes the least solution (`req.row.least`).
        if self.diags.len() == before
            && !joined
            && let (TyData::Fn { row: gr, .. }, TyData::Fn { row: wr, .. }) = (
                pool.get(self.infer.resolve(pool, gs)),
                pool.get(self.infer.resolve(pool, ws)),
            )
        {
            self.fit_row(gr, wr, n, what);
        }
        // An accepted conversion whose types still differ is explicit
        // (Rule TC-6): a wider row or declared variance.
        if self.diags.len() == before && !joined {
            let (gr, wr) = (
                self.infer.resolve(pool, got),
                self.infer.resolve(pool, want),
            );
            if gr != wr && ![gr, wr].iter().any(|t| pool.has_poison(*t)) {
                // A type still open here, as an open literal class's
                // (`types.literal.local.class.open`), may differ only once
                // it settles: the kind is decided then
                // (`settle_open_coercions`).
                if [gr, wr].iter().any(|t| pool.has_infer(*t)) {
                    let c = self.b.coerce(Coercion::Identity, NONE, r, want, n.index());
                    self.open_coercions.push((c, got, want));
                    return c;
                }
                return self.b.coerce(
                    Self::conversion_kind(pool, gr, wr),
                    NONE,
                    r,
                    want,
                    n.index(),
                );
            }
        }
        r
    }

    /// The lowered constructor type of the suspending function type `got`,
    /// `fn(A) -> Suspend[T] $ R` for `fn!(A) -> T $ R`, when `want` is
    /// an ordinary function type (`fn.type.suspend.weaken`,
    /// `fn.type.suspend.ctor`).
    pub(crate) fn suspend_ctor(&self, got: Ty, want: Ty) -> Option<Ty> {
        let pool = self.pool();
        let TyData::Fn {
            params,
            result,
            row,
            suspends: true,
            inputs,
            deps,
        } = pool.get(self.infer.shallow(pool, got))
        else {
            return None;
        };
        let TyData::Fn {
            suspends: false, ..
        } = pool.get(self.infer.shallow(pool, want))
        else {
            return None;
        };
        let suspend = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(self.cx.names.known.suspend),
            pool.list(&[result]),
        ));
        Some(
            pool.fn_ty(params, suspend, row)
                .inputs(inputs)
                .deps(deps)
                .intern(),
        )
    }

    /// The one `Fn[I, O, $R]` instantiation supplied for a concrete
    /// function value. A suspending function exposes the same lowered
    /// constructor that an expected concrete `fn` type gives it
    /// (`fn.type.suspend.weaken`, `fn.trait.suspend-weaken`).
    /// `t`, or a closure type's signature (`fn.closure.own-type`): the
    /// function type a call of the value checks against.
    pub(crate) fn fn_view(&self, t: Ty) -> Ty {
        match self.pool().get(t) {
            TyData::Closure { sig, .. } => sig,
            _ => t,
        }
    }

    pub(crate) fn fn_trait_args_of(&self, t: Ty) -> Option<[Ty; 3]> {
        let pool = self.pool();
        let TyData::Fn {
            params,
            result,
            row,
            suspends,
            inputs,
            ..
        } = pool.get(self.fn_view(self.resolved(self.infer.shallow(pool, t))))
        else {
            return None;
        };
        let input = pool.inputs_tuple(params, inputs);
        let output = if suspends {
            pool.intern_ty(&TyData::Adt(
                AdtId::Declared(self.cx.names.known.suspend),
                pool.list(&[result]),
            ))
        } else {
            result
        };
        Some([input, output, pool.intern_ty(&TyData::Row(row))])
    }

    /// Reports a mismatch and returns whether it did.
    ///
    /// `position` selects the error codes: a binary operator operand or
    /// range bound reports mixed integer signedness instead of a plain
    /// mismatch, and never implicit narrowing. It is a separate
    /// parameter so renaming a message label cannot change the code.
    pub(crate) fn expect_ty(
        &mut self,
        got: Ty,
        want: Ty,
        n: NodeRef<'_>,
        what: &str,
        position: ExpectPosition,
    ) -> bool {
        let pool = self.pool();
        if got == Ty::NEVER {
            return false;
        }
        let (got, want) = (self.norm_ty(got), self.norm_ty(want));
        let snap = self.infer.snapshot();
        if self.infer.unify(pool, got, want).is_err() {
            self.infer.rollback(snap);
            // `types.num.narrowing`: a value of a wider type of the same
            // numeric family where a narrower one is expected.
            if position != ExpectPosition::Operand && self.narrows(got, want) {
                let msg = format!(
                    "converting to a narrower type in {what}: expected {}, found {}; write the conversion",
                    self.show(want),
                    self.show(got)
                );
                self.err(Code::ImplicitNarrowing, n, &msg);
                return true;
            }
            let (want_s, got_s) = self.show_pair(want, got);
            // `types.variance.no-insertion`, `fn.type.variance-repr.excluded`:
            // variance would allow the conversion, but an element would
            // change representation.
            if self.repr_change(got, want, 0) {
                let msg = format!(
                    "in {what}: expected {want_s}, found {got_s}; variance never changes an element's representation, so convert the element yourself"
                );
                self.err(Code::VarianceRepresentationChange, n, &msg);
                return true;
            }
            if self.closure_mismatch_error(want, got, n, None) {
                return true;
            }
            let mut msg = format!("in {what}: expected {want_s}, found {got_s}");
            if want_s == got_s
                && let (TyData::Fn { deps: wd, .. }, TyData::Fn { deps: gd, .. }) = (
                    pool.get(self.infer.resolve(pool, want)),
                    pool.get(self.infer.resolve(pool, got)),
                )
                && wd != gd
                && let Some(note) = self.fn_deps_note(gd)
            {
                msg.push_str(&note);
            }
            // `types.num.binary.no-mix`, `expr.range.bound.signedness`: a
            // signed and an unsigned integer operand do not mix.
            let code = if position == ExpectPosition::Operand && self.mixes_signedness(got, want) {
                Code::MixedSignedness
            } else {
                Code::TypeMismatch
            };
            if code == Code::TypeMismatch {
                msg.push_str(&self.cold_call_hint(want, n));
            } else if code == Code::MixedSignedness {
                let span = self.cx.src.span(n);
                let value = &self.cx.src.text[span.lo as usize..span.hi as usize];
                let hint = if got == Ty::prim(hd_types::Prim::Usize)
                    || want == Ty::prim(hd_types::Prim::Usize)
                {
                    format!(
                        "; use `0` for a `usize` counter, or write `{want_s}({value})` for this operand"
                    )
                } else {
                    format!("; convert this operand explicitly with `{want_s}({value})`")
                };
                msg.push_str(&hint);
            }
            let hint = match pool.get(got) {
                TyData::Assoc {
                    trait_,
                    self_ty,
                    assoc,
                    ..
                } if trait_ == self.cx.names.known.add
                    && self.infer.resolve(pool, self_ty) == want
                    && self.cx.names.display_name(assoc) == "Out" =>
                {
                    format!("; constrain `{want_s} < Add[Out = {want_s}]`")
                }
                _ => String::new(),
            };
            self.err(code, n, &format!("{msg}{hint}"));
            // `types.num.no-implicit.fix`: write the conversion around the
            // value, as `i64(small)`.
            if code == Code::MixedSignedness
                || (code == Code::TypeMismatch && self.num_widens(got, want))
            {
                // A labelled field or argument: wrap the value after the
                // label. A shorthand `{ x }` names its value: it becomes
                // `x: i64(x)`.
                let ty = self.show(want);
                let label = matches!(
                    n.kind(),
                    SyntaxKind::DataFieldInit | SyntaxKind::NamedArgument
                );
                let (span, open) = match n.children().next() {
                    Some(value) if label => (self.cx.src.span(value), format!("{ty}(")),
                    None if label => {
                        let span = self.cx.src.span(n);
                        let name = &self.cx.src.text[span.lo as usize..span.hi as usize];
                        (span, format!("{name}: {ty}("))
                    }
                    _ => (self.cx.src.span(n), format!("{ty}(")),
                };
                self.diags.add_fix(
                    &format!("convert the value with `{ty}(...)`"),
                    if code == Code::MixedSignedness {
                        hd_diag::FixSafety::Suggestion
                    } else {
                        hd_diag::FixSafety::Exact
                    },
                    &[(span.before(), &open), (span.after(), ")")],
                );
                if code == Code::MixedSignedness {
                    self.other_integer_family_fix(got, want, n);
                }
            }
            return true;
        }
        false
    }

    /// Whether one of two types is a signed and the other an unsigned
    /// integer primitive.
    pub(crate) fn mixes_signedness(&self, a: Ty, b: Ty) -> bool {
        let pool = self.pool();
        let prim = |t: Ty| {
            let t = self.resolved(self.infer.resolve(pool, t));
            match pool.get(t) {
                TyData::Prim(p) if p.is_integer() => Some(p),
                _ => None,
            }
        };
        matches!((prim(a), prim(b)), (Some(x), Some(y)) if x.is_unsigned() != y.is_unsigned())
    }

    /// Whether `want` is a narrower numeric type than `got` in the same
    /// family (`types.num.families`); `usize` is 32 bits wide.
    fn narrows(&self, got: Ty, want: Ty) -> bool {
        self.family_widths(got, want).is_some_and(|(g, w)| w < g)
    }

    /// Whether `want` is a wider numeric type than `got` in the same
    /// family (`types.num.no-implicit.wider`).
    fn num_widens(&self, got: Ty, want: Ty) -> bool {
        self.family_widths(got, want).is_some_and(|(g, w)| w > g)
    }

    /// The bit widths of two numeric primitives of one family
    /// (`types.num.families`), `usize` counting as 32 bits.
    fn family_widths(&self, got: Ty, want: Ty) -> Option<(u32, u32)> {
        let pool = self.pool();
        let prim = |t: Ty| {
            let t = self.resolved(self.infer.resolve(pool, t));
            match pool.get(t) {
                TyData::Prim(p) if p.is_integer() || p.is_float() => Some(p),
                _ => None,
            }
        };
        let (g, w) = (prim(got)?, prim(want)?);
        let family = |p: hd_types::Prim| (p.is_float(), p.is_unsigned());
        let width = |p: hd_types::Prim| match p {
            hd_types::Prim::I8 | hd_types::Prim::U8 => 8,
            hd_types::Prim::I16 | hd_types::Prim::U16 => 16,
            hd_types::Prim::I32
            | hd_types::Prim::U32
            | hd_types::Prim::Usize
            | hd_types::Prim::F32 => 32,
            _ => 64,
        };
        (family(g) == family(w)).then(|| (width(g), width(w)))
    }

    /// Whether `got` would convert to `want` by variance if one element
    /// did not change representation: a covariant or contravariant type
    /// argument, a function parameter or a function result that converts
    /// only by trait-value construction or optional injection
    /// (`types.variance.no-insertion`).
    ///
    /// It walks the types' structure, so it stops at
    /// `hd_base::limits::TYPE_DEPTH`, past which a type is `type-too-large`.
    pub(crate) fn repr_change(&mut self, got: Ty, want: Ty, depth: u32) -> bool {
        enum Work {
            Repr(Ty, Ty, u32),
            Pair(Ty, Ty, bool, u32),
            Pairs(std::vec::IntoIter<(Ty, Ty, bool)>, bool, u32),
            AsPair,
        }
        let pool = self.pool();
        let mut result = Some(false);
        hd_base::stack::all(Work::Repr(got, want, depth), |work, stack| {
            match work {
                Work::Repr(got, want, depth) => {
                    result = Some(false);
                    if depth > hd_base::limits::TYPE_DEPTH {
                        return true;
                    }
                    let got = self.norm_ty(got);
                    let got = self.resolved(self.infer.resolve(pool, got));
                    let want = self.norm_ty(want);
                    let want = self.resolved(self.infer.resolve(pool, want));
                    let mut pairs = Vec::new();
                    match (pool.get(got), pool.get(want)) {
                        (
                            TyData::Adt(AdtId::Declared(def), xs),
                            TyData::Adt(AdtId::Declared(d2), ys),
                        ) if def == d2 => {
                            let vs = self.declared_variances(def);
                            for (j, (&x, &y)) in pool
                                .list_items(xs)
                                .iter()
                                .zip(pool.list_items(ys))
                                .enumerate()
                            {
                                pairs.push(match vs.get(j).copied().unwrap_or(0) {
                                    1 => (x, y, false),
                                    -1 => (y, x, false),
                                    _ => (x, y, true),
                                });
                            }
                        }
                        (
                            TyData::Fn {
                                params: xp,
                                result: xr,
                                ..
                            },
                            TyData::Fn {
                                params: yp,
                                result: yr,
                                ..
                            },
                        ) => {
                            let (xp, yp) = (pool.list_items(xp), pool.list_items(yp));
                            if xp.len() != yp.len() {
                                return true;
                            }
                            pairs.extend(xp.iter().zip(yp).map(|(&x, &y)| (y, x, false)));
                            pairs.push((xr, yr, false));
                        }
                        _ => return true,
                    }
                    stack.push(Work::Pairs(pairs.into_iter(), false, depth));
                }
                Work::Pair(from, to, invariant, depth) => {
                    result = if self.can_unify(from, to) {
                        Some(false)
                    } else if invariant {
                        None
                    } else if self.elem_converts(from, to) {
                        Some(true)
                    } else {
                        stack.push(Work::AsPair);
                        stack.push(Work::Repr(from, to, depth + 1));
                        None
                    };
                }
                Work::AsPair => result = (result == Some(true)).then_some(true),
                Work::Pairs(mut pairs, changed, depth) => {
                    if let Some(c) = result {
                        let changed = changed | c;
                        if let Some((from, to, invariant)) = pairs.next() {
                            stack.push(Work::Pairs(pairs, changed, depth));
                            stack.push(Work::Pair(from, to, invariant, depth));
                        } else {
                            result = Some(changed);
                        }
                    } else {
                        result = Some(false);
                    }
                }
            }
            true
        });
        result == Some(true)
    }

    /// Whether a value of type `from` converts to `to` only by building a
    /// trait value it implements, or by one optional injection.
    fn elem_converts(&mut self, from: Ty, to: Ty) -> bool {
        let pool = self.pool();
        let from = self.infer.resolve(pool, from);
        let from = self.resolved(from);
        let to = self.infer.resolve(pool, to);
        let to = self.resolved(to);
        if let Some((tv, mutable)) = self.dyn_ref_of(to) {
            return self.ref_of(from).is_some_and(|(inner, writable)| {
                (!mutable || writable) && self.dyn_fits(inner, tv)
            });
        }
        self.option_arg(to)
            .is_some_and(|inner| self.injects_into(from, to) && self.can_unify(from, inner))
    }

    /// Whether two types can unify, with no lasting effect.
    pub(crate) fn can_unify(&mut self, a: Ty, b: Ty) -> bool {
        let (a, b) = (self.norm_ty(a), self.norm_ty(b));
        let snap = self.infer.snapshot();
        let ok = self.infer.unify(self.pool(), a, b).is_ok();
        self.infer.rollback(snap);
        ok
    }

    /// A concrete value of type `got` converts to the trait value type
    /// `want` only when its implementation binds each associated type to
    /// the bound type (trait.dyn.binding.reference-convert): otherwise the vtable's
    /// slots would read another type than the value's methods return.
    pub(crate) fn check_value_bindings(&mut self, got: Ty, want: Ty, n: NodeRef<'_>) {
        let pool = self.pool();
        let TyData::TraitValue { bindings, .. } = pool.get(want) else {
            return;
        };
        for (assoc, bound) in bindings {
            let Some(hd_resolve::ItemData::AssocType { owner, .. }) =
                self.cx.lookup.item(assoc).map(|i| &i.data)
            else {
                continue;
            };
            let proj = pool.intern_ty(&TyData::Assoc {
                assoc,
                trait_: *owner,
                self_ty: got,
                args: TyList::EMPTY,
            });
            let Ok(t) = self.normalize(proj) else {
                continue;
            };
            // The bound type may fix what inference left open, as a
            // literal's type in `Pair { key: 1 }`.
            if matches!(pool.get(t), TyData::Assoc { .. })
                || pool.has_poison(t)
                || pool.has_poison(bound)
                || self.infer.unify(pool, t, bound).is_ok()
            {
                continue;
            }
            let t = self.infer.resolve(pool, t);
            let msg = format!(
                "{} binds `{}` to {}, but the trait value type binds it to {}",
                self.show(got),
                self.cx.names.display_name(assoc),
                self.show(t),
                self.show(bound)
            );
            self.err(Code::TypeMismatch, n, &msg);
            return;
        }
    }

    /// Solves `tref` now, learning what the answer fixes; `Ok(None)` when
    /// it waits for inference.
    pub(crate) fn require_ref(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
    ) -> StageResult<Option<hd_types::solver::Evidence>> {
        self.require_ref_noting(tref, at, Code::UnsatisfiedTraitBound)
    }

    /// [`Self::require_ref_as`] for an obligation whose impl the body takes
    /// to call it now or hand it to a callee: the module's initialization
    /// reaches that impl (`module.init.definite.implicit`). An impl not
    /// found yet is chosen after the statement's facts are taken, so it
    /// stands for every impl of the trait. A failure adds nothing.
    pub(crate) fn require_ref_noting(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
    ) -> StageResult<Option<hd_types::solver::Evidence>> {
        let trait_ = tref.trait_;
        let waiting = self.pending.len();
        let ev = self.require_ref_as(tref, at, code)?;
        if ev.is_some() || self.pending.len() > waiting {
            self.note_impl_use(trait_, ev.as_ref());
        }
        Ok(ev)
    }

    /// Retype only the inference classes that actually took the unsigned
    /// literal default. Explicit usize arguments remain untouched.
    fn integer_variant(&self, t: Ty, replacement: Ty, changed: &std::cell::Cell<bool>) -> Ty {
        let pool = self.pool();
        if self
            .infer
            .class_of(pool, t)
            .is_some_and(|c| self.fell_back.contains(&c))
        {
            changed.set(true);
            return replacement;
        }
        let t = self.infer.shallow(pool, t);
        if !pool.has_infer(t) {
            return t;
        }
        let list = |args| {
            pool.list(
                &pool
                    .list_items(args)
                    .iter()
                    .map(|t| self.integer_variant(*t, replacement, changed))
                    .collect::<Vec<_>>(),
            )
        };
        let data = match pool.get(t) {
            TyData::Adt(def, args) => TyData::Adt(def, list(args)),

            TyData::Ref {
                inner,
                mutable,
                counted,
            } => TyData::Ref {
                inner: self.integer_variant(inner, replacement, changed),
                mutable,
                counted,
            },
            _ => return self.infer.resolve(pool, t),
        };
        pool.intern_ty(&data)
    }

    fn integer_default_hint_helps(&mut self, origin: TraitRef) -> bool {
        if self.fell_back.is_empty() {
            return false;
        }
        let pool = self.pool();
        for int in [
            hd_types::Prim::I32,
            hd_types::Prim::I64,
            hd_types::Prim::I8,
            hd_types::Prim::I16,
            hd_types::Prim::U8,
            hd_types::Prim::U16,
            hd_types::Prim::U32,
            hd_types::Prim::U64,
        ] {
            let changed = std::cell::Cell::new(false);
            let replacement = Ty::prim(int);
            let self_ty = self.integer_variant(origin.self_ty, replacement, &changed);
            let args = pool.list(
                &pool
                    .list_items(origin.args)
                    .iter()
                    .map(|t| self.integer_variant(*t, replacement, &changed))
                    .collect::<Vec<_>>(),
            );
            if !changed.get() {
                return false;
            }
            if pool.has_poison(self_ty) || pool.list_items(args).iter().any(|t| pool.has_poison(*t))
            {
                return false;
            }
            // Advice must not learn types or consume the body's work budget.
            // Each optional explanation has its own bounded solver query.
            let mark = self.infer.trial_mark();
            let memo = std::mem::take(&mut self.memo);
            let fuel = std::mem::replace(&mut self.fuel, Fuel::new(4096));
            let answer = self.solve(TraitRef {
                trait_: origin.trait_,
                self_ty,
                args,
            });
            self.fuel = fuel;
            self.memo = memo;
            self.infer.rollback_trial(mark);
            if matches!(answer, Ok(Answer::Holds { evidence, .. }) if !matches!(evidence, Evidence::Poison))
            {
                return true;
            }
        }
        false
    }

    /// An unmet `'static` bound is a local reference escaping to the
    /// parameter (`ref.generic.static.error`).
    fn bound_code(&self, trait_: DefId, code: Code) -> Code {
        if trait_ == self.cx.names.known.static_bound && code == Code::UnsatisfiedTraitBound {
            Code::LocalReferenceEscapes
        } else {
            code
        }
    }

    /// Whether `e` is the value of a `${...}` interpolation: its parent,
    /// the node just before it in preorder, is that `Interpolation`.
    fn interpolated(&self, e: NodeRef<'_>) -> bool {
        let Some(before) = e.index().raw().checked_sub(1) else {
            return false;
        };
        let parent = self
            .cx
            .src
            .parse
            .tree
            .node(hd_base::NodeIdx::from_raw(before));
        parent.kind() == SyntaxKind::Interpolation
            && parent.children().next().map(NodeRef::index) == Some(e.index())
    }

    /// The name of the one value of the string literal `e` when that value
    /// is a `$name` piece, which has no node of its own; `None` for any
    /// other node or a string with another value.
    fn sole_name_piece(&self, e: NodeRef<'_>) -> Option<String> {
        use hd_resolve::literal::{Piece, decode_piece, strip_piece};
        if e.kind() != SyntaxKind::StringExpr || e.children().next().is_some() {
            return None;
        }
        let mut names = Vec::new();
        for t in e.direct_tokens() {
            let Some(kind) = self.cx.src.tkind(t).filter(|k| {
                matches!(
                    k,
                    TokenKind::String | TokenKind::StrHead | TokenKind::StrMid | TokenKind::StrTail
                )
            }) else {
                continue;
            };
            let mut pieces = Vec::new();
            decode_piece(strip_piece(self.cx.src.text(t), kind), &mut pieces);
            names.extend(pieces.into_iter().filter_map(|p| match p {
                Piece::Name(n) => Some(n),
                Piece::Text(_) => None,
            }));
        }
        match names.as_slice() {
            [name] => Some(name.clone()),
            _ => None,
        }
    }

    fn bound_message(&mut self, tref: TraitRef, origin: TraitRef, at: NodeRef<'_>) -> String {
        let pool = self.pool();
        if tref.trait_ == self.cx.names.known.static_bound {
            let ty = self.resolved(self.infer.resolve(pool, tref.self_ty));
            return if crate::local_refs::holds_local_ref(pool, ty) {
                format!(
                    "a local reference never escapes to a type parameter bounded by `'static`, and `{}` holds one",
                    self.show(ty)
                )
            } else {
                format!(
                    "`{}` may hold a local reference, so it does not meet `'static`; its type parameter needs the bound `'static`",
                    self.show(ty)
                )
            };
        }
        let trait_ty = pool.intern_ty(&TyData::TraitValue {
            def: tref.trait_,
            args: tref.args,
            bindings: vec![],
        });
        let ty = self.resolved(self.infer.resolve(pool, tref.self_ty));
        let mut msg = format!(
            "{} does not implement {}",
            self.show(ty),
            self.show(trait_ty)
        );
        msg.push_str(crate::written_bounds::float_order_note(
            pool,
            self.cx.names.known.ord,
            ty,
            trait_ty,
        ));
        msg.push_str(&self.marker_part(tref.trait_, ty));
        if self.integer_default_hint_helps(origin) {
            msg.push_str("; integer literals defaulted to `usize`");
        }
        let optional = self.option_arg(ty).is_some();
        let collection = matches!(pool.get(ty), TyData::Adt(AdtId::Declared(def), _) if def == self.cx.names.known.list || def == self.cx.names.known.map)
            || matches!(pool.get(ty), TyData::Adt(AdtId::Product { .. }, _));
        if tref.trait_ == self.cx.names.known.display && (optional || collection) {
            let value = if at.kind() == SyntaxKind::NameExpr || self.interpolated(at) {
                Some(at)
            } else if at.kind() == SyntaxKind::CallExpr {
                Src::child(at, SyntaxKind::ArgumentList)
                    .and_then(|args| args.children().next())
                    .and_then(|arg| arg.children().next())
            } else {
                None
            };
            if let Some(value) = value {
                let span = self.cx.src.span(value);
                let value = &self.cx.src.text[span.lo as usize..span.hi as usize];
                let _ = write!(msg, "; use `debug({value})`");
            } else if let Some(name) = self.sole_name_piece(at) {
                let _ = write!(msg, "; use `debug({name})`");
            } else {
                msg.push_str("; use `debug(...)`");
            }
            if optional {
                msg.push_str(" or `unwrap_or(...)`");
            }
        }
        msg
    }

    /// Offer debug formatting only for a directly braced collection name.
    fn collection_interpolation_fix(&mut self, ty: Ty, at: NodeRef<'_>) {
        let syn = at.index();
        if at.kind() != SyntaxKind::NameExpr || syn.raw() == 0 {
            return;
        }
        // Preorder puts the interpolation wrapper immediately before its first child.
        let parent = self
            .cx
            .src
            .parse
            .tree
            .node(hd_base::NodeIdx::from_raw(syn.raw() - 1));
        if parent.kind() != SyntaxKind::Interpolation
            || parent.children().next().map(NodeRef::index) != Some(syn)
        {
            return;
        }
        let pool = self.pool();
        let ty = self.resolved(self.infer.resolve(pool, ty));
        if !matches!(pool.get(ty), TyData::Adt(AdtId::Declared(def), _)
            if def == self.cx.names.known.list || def == self.cx.names.known.map)
            || pool.has_infer(ty)
            || pool.has_poison(ty)
        {
            return;
        }
        let span = self.cx.src.span(at);
        let sym = self.cx.names.syms.intern("debug");
        let init = self.cx.init.borrow();
        if self.find_local(sym).is_some()
            || self.cx.locals.at(sym, span.lo).is_some()
            || init.globals.contains_key(&sym)
            || init.earlier.contains_key(&sym)
        {
            return;
        }
        drop(init);
        let Some(binding) = self.cx.scope_at(span.lo).lookup(sym) else {
            return;
        };
        if binding.kind != hd_resolve::BindingKind::Item
            || DefId::from_raw(binding.value) != self.cx.names.known.debug_fn
        {
            return;
        }
        // A proposed edit must neither learn types nor spend the body's fuel.
        let mark = self.infer.trial_mark();
        let memo = std::mem::take(&mut self.memo);
        let fuel = std::mem::replace(&mut self.fuel, Fuel::new(4096));
        let answer = self.solve(TraitRef {
            trait_: self.cx.names.known.debug,
            self_ty: ty,
            args: pool.list(&[]),
        });
        self.fuel = fuel;
        self.memo = memo;
        self.infer.rollback_trial(mark);
        if !matches!(answer, Ok(Answer::Holds { evidence, .. }) if !matches!(evidence, Evidence::Poison))
        {
            return;
        }
        self.diags.add_fix(
            "format the collection with `debug`",
            hd_diag::FixSafety::Exact,
            &[(span.before(), "debug("), (span.after(), ")")],
        );
    }

    pub(crate) fn has_poisoned_impl(&mut self, target: Ty) -> bool {
        let pool = self.pool();
        let target = self.resolved(target);
        for item in self.cx.lookup.poisoned_impls() {
            let ItemData::Impl { self_ty, .. } = item.data else {
                continue;
            };
            let mark = self.infer.trial_mark();
            let args: Vec<_> = item
                .generics
                .iter()
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect();
            let pattern = pool.subst_owner(self_ty, item.def, &args);
            let found = self.infer.unify(pool, pattern, target).is_ok();
            self.infer.rollback_trial(mark);
            if found {
                return true;
            }
        }
        false
    }

    /// [`Self::require_ref`], reporting a failure with `code`.
    pub(crate) fn require_ref_as(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
    ) -> StageResult<Option<Evidence>> {
        self.require_ref_source(tref, at, code, None, None, Ref(NONE))
    }

    pub(crate) fn require_param_bound(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        param: ParamRef,
        bound: usize,
    ) -> StageResult<Option<Evidence>> {
        let pending = self.pending.len();
        let ev = self.require_ref_source(
            tref,
            at,
            Code::UnsatisfiedTraitBound,
            Some(RegionSource::Bound(param, bound)),
            None,
            Ref(NONE),
        )?;
        if ev.is_some() || self.pending.len() > pending {
            self.note_impl_use(tref.trait_, ev.as_ref());
        }
        Ok(ev)
    }

    pub(crate) fn require_value_bound(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
        value: Ref,
    ) -> StageResult<Option<Evidence>> {
        let source = RegionSource::Value(value, self.b.ty_of(value));
        let report = BoundReport {
            root: tref.self_ty,
            kind: BoundReportKind::Dependent,
            cause: self.report_origins.value(value),
        };
        self.require_ref_source(tref, at, code, Some(source), Some(report), value)
    }

    /// A caller-known failed type, retaining its formed type while tracking
    /// the prerequisite error. Direct written/constructor reports are never
    /// suppressed merely because another site reported the same predicate.
    pub(crate) fn require_root_bound(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
        root: Ty,
        kind: BoundReportKind,
    ) -> StageResult<Option<Evidence>> {
        let cause = if kind == BoundReportKind::Primary {
            Some(
                self.report_site
                    .unwrap_or_else(|| self.construction_cause(at.index(), root)),
            )
        } else if kind == BoundReportKind::Constructor {
            self.report_site
        } else {
            None
        };
        self.require_reported_bound(tref, at, code, BoundReport { root, kind, cause }, Ref(NONE))
    }

    /// A value-dependent obligation supplies its actual receiver's cause
    /// explicitly; ambient method checking never lends it to a static call.
    pub(crate) fn require_reported_bound(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
        report: BoundReport,
        operand: Ref,
    ) -> StageResult<Option<Evidence>> {
        self.require_ref_source(tref, at, code, None, Some(report), operand)
    }

    pub(crate) fn require_reported_bound_noting(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
        report: BoundReport,
        operand: Ref,
    ) -> StageResult<Option<Evidence>> {
        let waiting = self.pending.len();
        let ev = self.require_reported_bound(tref, at, code, report, operand)?;
        if ev.is_some() || self.pending.len() > waiting {
            self.note_impl_use(tref.trait_, ev.as_ref());
        }
        Ok(ev)
    }

    /// The root-aware equivalent of `require_ref_noting`; constructor-bound
    /// checks use the non-noting form, preserving their initialization facts.
    pub(crate) fn require_root_bound_noting(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
        root: Ty,
        kind: BoundReportKind,
    ) -> StageResult<Option<Evidence>> {
        let waiting = self.pending.len();
        let ev = self.require_root_bound(tref, at, code, root, kind)?;
        if ev.is_some() || self.pending.len() > waiting {
            self.note_impl_use(tref.trait_, ev.as_ref());
        }
        Ok(ev)
    }

    /// This suffix contains only the call's own proof/choice rows: callers
    /// open it after checking arguments. Each row is linked once, not once
    /// per enclosing expression. No pending producer is rescheduled.
    pub(crate) fn link_pending_call(
        &mut self,
        waiting: std::ops::Range<usize>,
        result: Ref,
        at: hd_base::NodeIdx,
    ) {
        for goal in &mut self.pending[waiting] {
            crate::work::scan_work(1);
            if goal.at == at
                && goal.operand.0 != NONE
                && goal.report.is_some_and(|r| {
                    matches!(
                        r.kind,
                        BoundReportKind::Dependent | BoundReportKind::ImplPrerequisite
                    )
                })
            {
                goal.result = result;
            }
        }
    }

    /// Report an already failed, closed prerequisite after root obligations.
    /// Its canonical leaf is a concrete caller-independent goal: no variable
    /// mapping or retained-failure carrier is needed. The existing settlement
    /// removes it on its first failed pass. Unknown leaves stay immediate.
    pub(crate) fn defer_failed_bound(
        &mut self,
        failure: &FailInfo,
        at: NodeRef<'_>,
        report: BoundReport,
        requirement: Option<(DefId, Ty, Ty)>,
        operand: Ref,
    ) -> bool {
        let leaf = failure.leaf;
        // Candidate trials must see the failure immediately so their existing
        // diagnostic checkpoint still rejects the candidate.
        if self.open_trials != 0
            || leaf.n_vars != 0
            || leaf.kind != hd_types::solver::GoalKind::Implements
        {
            return false;
        }
        let (method, context_bound, tref) = if let Some((method, subject, bound)) = requirement {
            let pool = self.pool();
            let closed = |ty| !pool.has_infer(ty) && !pool.has_assoc(ty) && !pool.has_poison(ty);
            if !closed(subject) || !closed(bound) {
                return false;
            }
            let TyData::TraitValue { def, args, .. } = pool.get(bound) else {
                return false;
            };
            (
                method,
                bound,
                TraitRef {
                    trait_: def,
                    self_ty: subject,
                    args,
                },
            )
        } else {
            (
                DefId::NONE,
                Ty::VOID,
                TraitRef {
                    trait_: leaf.trait_,
                    self_ty: leaf.self_ty,
                    args: leaf.args,
                },
            )
        };
        self.pending.push(PendingGoal {
            operand,
            result: hd_tir::ir::Ref(hd_tir::ir::NONE),
            region_source: None,
            report: Some(report),
            tref,
            at: at.index(),
            kind: Waiting::Bound {
                code: Code::UnsatisfiedTraitBound,
                method,
                context_bound,
            },
        });
        true
    }

    /// Exercise the real delayed-failure lifecycle, including solver memo work.
    #[cfg(feature = "testing")]
    pub(crate) fn deferred_bound_work(&mut self, width: usize, depth: usize) -> (u64, usize) {
        let pool = self.pool();
        let mut root = pool.intern_ty(&TyData::Prim(hd_types::Prim::F64));
        for _ in 0..depth {
            root = pool.product(pool.list(&[root]), None);
        }
        let failure = FailInfo {
            leaf: hd_types::solver::CanonGoal {
                kind: hd_types::solver::GoalKind::Implements,
                n_vars: 0,
                trait_: self.cx.names.known.hash,
                self_ty: root,
                args: TyList::EMPTY,
            },
            chain: Vec::new(),
            reason: hd_types::solver::FailReason::NoImpl,
            learned: Vec::new(),
        };
        let at = self.cx.src.parse.tree.root();
        let report = BoundReport {
            root,
            kind: BoundReportKind::ImplPrerequisite,
            cause: None,
        };
        self.open_trials += 1;
        assert!(!self.defer_failed_bound(&failure, at, report, None, Ref(NONE)));
        self.open_trials -= 1;
        let mut unknown = failure.clone();
        unknown.leaf.n_vars = 1;
        assert!(!self.defer_failed_bound(&unknown, at, report, None, Ref(NONE)));
        assert!(self.pending.is_empty());
        for _ in 0..width {
            assert!(self.defer_failed_bound(&failure, at, report, None, Ref(NONE)));
        }
        let before = self.cx.global.stats();
        for goal in std::mem::take(&mut self.pending) {
            assert!(matches!(
                self.settle_goal(goal, Defaults::None, false),
                Ok(true)
            ));
        }
        let after = self.cx.global.stats();
        (
            after.hits + after.misses - before.hits - before.misses,
            self.pending.len(),
        )
    }

    /// Exercise real settlement with consumer-first ordering and no reschedule.
    #[cfg(feature = "testing")]
    pub(crate) fn pending_origin_protocol(&mut self) {
        let root = self.pool().intern_ty(&TyData::Prim(hd_types::Prim::F64));
        let node = self.cx.src.parse.tree.root().index();
        let cause = crate::report_origins::Cause { node, root };
        let source = Ref(100);
        let middle = Ref(101);
        let result = Ref(102);
        self.report_origins.set_value(source, Some(cause), false);
        let hash = self.cx.names.known.hash;
        let goal = |operand, result| PendingGoal {
            operand,
            result,
            region_source: None,
            report: Some(BoundReport {
                root,
                // The protocol starts after a caller has established that
                // this prerequisite belongs to the receiver's own head.
                kind: BoundReportKind::ImplPrerequisite,
                cause: None,
            }),
            tref: TraitRef {
                trait_: hash,
                self_ty: root,
                args: TyList::EMPTY,
            },
            at: node,
            kind: Waiting::Bound {
                code: Code::UnsatisfiedTraitBound,
                method: DefId::NONE,
                context_bound: Ty::VOID,
            },
        };
        let consumer = goal(middle, result);
        let producer = goal(source, middle);
        let before = self.diags.len();
        let good_result = Ref(104);
        let mut holding = goal(source, good_result);
        holding.tref = TraitRef {
            trait_: self.cx.names.known.copy,
            self_ty: Ty::I32,
            args: TyList::EMPTY,
        };
        assert!(
            matches!(self.solve(holding.tref), Ok(Answer::Holds { .. })),
            "the control must really hold"
        );
        assert!(matches!(
            self.settle_goal(holding, Defaults::None, true),
            Ok(true)
        ));
        assert_eq!(
            self.report_origins.value(good_result),
            None,
            "a holding producer never tags its result"
        );
        assert_eq!(self.diags.len(), before);
        assert!(matches!(
            self.settle_goal(consumer, Defaults::None, true),
            Ok(true)
        ));
        assert_eq!(self.report_origins.value(result), None);
        assert_eq!(
            self.diags.len(),
            before + 1,
            "unknown downstream reports locally"
        );
        assert!(matches!(
            self.settle_goal(producer, Defaults::None, true),
            Ok(true)
        ));
        assert_eq!(self.report_origins.value(middle), Some(cause));
        assert_eq!(
            self.diags.len(),
            before + 2,
            "producer establishes its distinct root"
        );
        let later_result = Ref(103);
        let later_consumer = goal(middle, later_result);
        assert!(matches!(
            self.settle_goal(later_consumer, Defaults::None, true),
            Ok(true)
        ));
        assert_eq!(
            self.report_origins.value(result),
            None,
            "the earlier consumer is not revisited"
        );
        assert_eq!(
            self.report_origins.value(later_result),
            Some(cause),
            "a suppressed duplicate still tags its result"
        );
        assert_eq!(
            self.diags.len(),
            before + 2,
            "known dependent does not re-report"
        );
        let unknown_result = Ref(105);
        let mut unknown_head = goal(source, unknown_result);
        unknown_head.report = Some(BoundReport {
            root,
            kind: BoundReportKind::Dependent,
            cause: None,
        });
        assert!(matches!(
            self.settle_goal(unknown_head, Defaults::None, true),
            Ok(true)
        ));
        assert_eq!(
            self.report_origins.value(unknown_result),
            None,
            "an unproven receiver-only head never lends a cause to its result"
        );
        assert_eq!(
            self.diags.len(),
            before + 3,
            "an unknown head reports locally rather than sharing an existing root"
        );
    }

    #[cfg(feature = "testing")]
    pub(crate) fn pending_origin_link_work(&mut self, width: usize) -> u64 {
        let node = self.cx.src.parse.tree.root().index();
        let root = self.pool().intern_ty(&TyData::Prim(hd_types::Prim::F64));
        for _ in 0..width {
            self.pending.push(PendingGoal {
                operand: Ref(100),
                result: Ref(NONE),
                region_source: None,
                report: Some(BoundReport {
                    root,
                    kind: BoundReportKind::Dependent,
                    cause: None,
                }),
                tref: TraitRef {
                    trait_: self.cx.names.known.hash,
                    self_ty: root,
                    args: TyList::EMPTY,
                },
                at: node,
                kind: Waiting::Bound {
                    code: Code::UnsatisfiedTraitBound,
                    method: DefId::NONE,
                    context_bound: Ty::VOID,
                },
            });
        }
        let ((), work) =
            crate::work::count_scan_work(|| self.link_pending_call(0..width, Ref(101), node));
        assert!(self.pending.iter().all(|goal| goal.result == Ref(101)));
        work
    }

    pub(crate) fn failed_bound_key(
        &mut self,
        _root: Ty,
        info: &FailInfo,
        cause: Option<crate::report_origins::Cause>,
    ) -> Option<FailedBoundKey> {
        // Canonical placeholders may refer to different inference subjects.
        // Never merge those or unresolved receiver types.
        if info.leaf.n_vars != 0 {
            return None;
        }
        let cause = cause?;
        let root =
            crate::reported_bounds::closed_report_root(&self.infer, self.pool(), cause.root)?;
        Some(FailedBoundKey {
            leaf: info.leaf,
            origin: {
                let span = self.cx.src.span(self.cx.src.parse.tree.node(cause.node));
                (span.file, span.lo, span.hi)
            },
            root,
            env: self.env.renew_key(self.cx.global),
            universe: self.cx.impls.universe,
            stretch: self.impl_stretch,
        })
    }

    fn require_ref_source(
        &mut self,
        tref: TraitRef,
        at: NodeRef<'_>,
        code: Code,
        source: Option<RegionSource>,
        report: Option<BoundReport>,
        operand: Ref,
    ) -> StageResult<Option<Evidence>> {
        let origin = tref;
        let pool = self.pool();
        // Projections with a known base normalize before the goal is
        // solved (`crates/hd_check/DESIGN.md` (trait solver) §4.3, point 3).
        let mut tref = TraitRef {
            trait_: tref.trait_,
            self_ty: self.norm_ty(self.infer.resolve(pool, tref.self_ty)),
            args: pool.list(
                &pool
                    .list_items(tref.args)
                    .iter()
                    .copied()
                    .map(|a| {
                        let a = self.infer.resolve(pool, a);
                        self.norm_ty(a)
                    })
                    .collect::<Vec<_>>(),
            ),
        };
        // `Instantiations` and ordinary `Implements` goals both see the
        // compiler-supplied `Fn` implementation. The general solver owns
        // the plain-function case; the checker also admits the lowered
        // constructor of a suspending function, whose coercion is driven
        // by its generic bound rather than an expected concrete type.
        if let Some(evidence) = self.function_evidence(tref) {
            return Ok(Some(evidence));
        }
        let mut answer = self.solve(tref)?;
        // One implementation alone may fix what a generic parameter's
        // bound at a call waits on (`types.literal.local.obligation.single`);
        // the bound is then solved once more, and what still waits waits as
        // before. A receiver's or an opaque result's bound is no such bound.
        if matches!(answer, Answer::Stalled { .. })
            && matches!(source, Some(RegionSource::Bound(..)))
            && self.single_impl_fixes(tref)
        {
            let resolve = |me: &mut Self, t: Ty| {
                let t = me.infer.resolve(pool, t);
                me.norm_ty(t)
            };
            let args: Vec<Ty> = (pool.list_items(tref.args).iter())
                .map(|&a| resolve(self, a))
                .collect();
            tref = TraitRef {
                trait_: tref.trait_,
                self_ty: resolve(self, tref.self_ty),
                args: pool.list(&args),
            };
            answer = self.solve(tref)?;
        }
        self.consume_bound_answer(
            origin,
            (tref, answer, false),
            at,
            code,
            source,
            (report, operand),
        )
    }

    /// Consume the expected literal target's already obtained proof once.
    pub(crate) fn require_root_answer_noting(
        &mut self,
        tref: TraitRef,
        answer: Answer,
        at: NodeRef<'_>,
        code: Code,
        root: Ty,
    ) -> StageResult<Option<Evidence>> {
        let waiting = self.pending.len();
        let cause = Some(self.construction_cause(at.index(), root));
        let ev = self.consume_bound_answer(
            tref,
            (tref, answer, true),
            at,
            code,
            None,
            (
                Some(BoundReport {
                    root,
                    kind: BoundReportKind::Constructor,
                    cause,
                }),
                Ref(NONE),
            ),
        )?;
        if ev.is_some() || self.pending.len() > waiting {
            self.note_impl_use(tref.trait_, ev.as_ref());
        }
        Ok(ev)
    }

    /// A failed implementation may depend on arguments unrelated to its
    /// receiver. Inherit a cause only when the declaration's cached head
    /// fact proves every implementation parameter belongs to that receiver.
    fn check_receiver_report(
        &self,
        report: &mut Option<BoundReport>,
        operand: &mut Ref,
        info: &FailInfo,
    ) {
        let Some(report) = report
            .as_mut()
            .filter(|r| r.kind == BoundReportKind::Dependent)
        else {
            return;
        };
        let receiver_only = info.chain.first().is_some_and(|step| {
            self.cx
                .impl_table(step.impl_row.module)
                .and_then(|table| table.self_head_params.get(step.impl_row.row as usize))
                .copied()
                .unwrap_or(false)
        });
        if receiver_only {
            // Preserve the validated fact when the existing queue stores
            // only the failed leaf rather than its implementation chain.
            report.kind = BoundReportKind::ImplPrerequisite;
        } else {
            report.cause = None;
            *operand = Ref(NONE);
        }
    }

    fn consume_bound_answer(
        &mut self,
        origin: TraitRef,
        (tref, answer, literal_leaf): (TraitRef, Answer, bool),
        at: NodeRef<'_>,
        code: Code,
        source: Option<RegionSource>,
        report: (Option<BoundReport>, Ref),
    ) -> StageResult<Option<Evidence>> {
        let (mut report, mut operand) = report;
        if let Answer::Fails(info) = &answer {
            self.check_receiver_report(&mut report, &mut operand, info);
        }
        let pool = self.pool();
        if let Answer::Holds { obligations, .. } = &answer
            && let Some(source) = source.filter(|_| !obligations.is_empty())
        {
            self.region_uses
                .push((at.index(), source, tref, obligations.clone()));
        }
        if !self.learn_goal_arguments(&answer) {
            let msg = self.bound_message(tref, origin, at);
            let code = self.bound_code(tref.trait_, code);
            self.err(code, at, &msg);
            return Ok(None);
        }
        if report.is_some_and(|r| {
            matches!(
                r.kind,
                BoundReportKind::Dependent | BoundReportKind::ImplPrerequisite
            ) && r.cause.is_some()
                && r.cause == self.active_receiver_cause()
        }) && at.index() == self.receiver_call_site
            && matches!(&answer, Answer::Fails(_))
        {
            self.receiver_cause_used = true;
        }
        match ProofAnswer::try_from(answer)? {
            ProofAnswer::Holds { evidence, .. } => Ok(Some(evidence)),
            ProofAnswer::Fails(info) => {
                // A trait argument in error, as a projection whose proof is
                // past its depth leaves, was reported where it failed.
                if self.has_poisoned_impl(tref.self_ty)
                    || pool
                        .list_items(tref.args)
                        .iter()
                        .any(|&a| pool.has_poison(a))
                {
                    return Ok(Some(Evidence::Poison));
                }
                let report_root = report.map(|r| {
                    if r.root == origin.self_ty {
                        tref.self_ty
                    } else {
                        r.root
                    }
                });
                let reported = report_root.and_then(|root| {
                    self.failed_bound_key(root, &info, report.and_then(|r| r.cause))
                });
                if report.is_some_and(|r| r.kind != BoundReportKind::Primary)
                    && reported.is_some_and(|key| self.reported_bounds.contains(&key))
                {
                    return Ok(Some(Evidence::Poison));
                }
                // A `Copy` bound adds no second error where another
                // bound already failed (`ref.copy.generic.explicit`).
                let span = self.cx.src.span(at);
                if tref.trait_ == self.cx.names.known.copy
                    && (0..self.diags.code.len()).any(|i| {
                        self.diags.code[i] == Code::UnsatisfiedTraitBound
                            && self.diags.primary[i] == span
                    })
                {
                    return Ok(None);
                }
                // Value-call goals keep their original trait for call_choice;
                // never replace one by a leaf goal then label it a method call.
                if !matches!(source, Some(RegionSource::Value(..)))
                    && let Some(report) = report
                    && (report.kind == BoundReportKind::ImplPrerequisite
                        || (report.kind == BoundReportKind::Dependent && !info.chain.is_empty()))
                    && self.defer_failed_bound(&info, at, report, None, operand)
                {
                    return Ok(None);
                }
                let (msg, failed_trait) = if literal_leaf && !info.chain.is_empty() {
                    (self.bound_failure_leaf(&info), info.leaf.trait_)
                } else {
                    (self.bound_message(tref, origin, at), tref.trait_)
                };
                let code = self.bound_code(failed_trait, code);
                self.err(code, at, &msg);
                // Ordinary formatting may resolve the failed subject.
                // Reuse that cached closed type when available; diagnostic
                // key construction itself still performs no type walk.
                let reported = reported.or_else(|| {
                    report_root.and_then(|root| {
                        self.failed_bound_key(root, &info, report.and_then(|r| r.cause))
                    })
                });
                // A use does not establish a construction's failed type.
                // A known value's specific written cause may also seed it;
                // unknown uses still cannot merge independent same-typed values.
                if report.is_some_and(|r| {
                    matches!(
                        r.kind,
                        BoundReportKind::Primary | BoundReportKind::Constructor
                    ) || r.cause.is_some()
                }) && let Some(key) = reported
                {
                    self.reported_bounds.insert(key);
                }
                if code == Code::UnsatisfiedTraitBound && tref.trait_ == self.cx.names.known.display
                {
                    self.collection_interpolation_fix(tref.self_ty, at);
                }
                Ok(None)
            }
            ProofAnswer::Stalled => {
                self.pending.push(PendingGoal {
                    operand,
                    result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                    region_source: source,
                    report,
                    tref,
                    at: at.index(),
                    kind: Waiting::Bound {
                        code,
                        method: DefId::NONE,
                        context_bound: Ty::VOID,
                    },
                });
                Ok(None)
            }
            ProofAnswer::TooLarge => {
                self.marker_too_large(tref, at);
                Ok(None)
            }
            ProofAnswer::Overflow => {
                self.bound_depth_error(tref, at);
                Ok(None)
            }
        }
    }

    /// The existing failed-leaf wording, shared with derived-bound errors.
    pub(crate) fn bound_failure_leaf(&self, info: &FailInfo) -> String {
        format!(
            "{} does not implement {}",
            self.show(info.leaf.self_ty),
            self.cx.names.display_name(info.leaf.trait_)
        )
    }

    /// `types.limit.type-size.error`, for a marker whose part grows past
    /// `TYPE_DEPTH` through a generic recursion (`sealed::declared`).
    fn marker_too_large(&mut self, tref: TraitRef, at: NodeRef<'_>) {
        let msg = format!(
            "proving that {} implements {} needs a type that nests deeper than the compiler allows",
            self.show(tref.self_ty),
            self.cx.names.display_name(tref.trait_)
        );
        self.err(Code::TypeTooLarge, at, &msg);
    }

    /// `trait.bound.depth.limit`, for immediate and pending proofs alike.
    fn bound_depth_error(&mut self, tref: TraitRef, at: NodeRef<'_>) {
        let msg = format!(
            "the proof that {} implements {} needs more than 64 nested bounds",
            self.show(tref.self_ty),
            self.cx.names.display_name(tref.trait_)
        );
        self.depth_err(self.cx.src.span(at), &msg);
    }

    pub(crate) fn solve(&mut self, tref: TraitRef) -> StageResult<Answer> {
        self.solve_goal(&Goal::Implements {
            tref,
            bindings: vec![],
        })
    }

    /// Apply a selected head's remapped equations even if a nested proof
    /// waits or fails. Literal classes and the occurs check still constrain them.
    fn learn_goal_arguments(&mut self, answer: &Answer) -> bool {
        let learned = match answer {
            Answer::Holds { learned, .. } | Answer::Stalled { learned, .. } => learned,
            Answer::Fails(info) => &info.learned,
            _ => return true,
        };
        if learned.is_empty() {
            return true;
        }
        let pool = self.pool();
        self.infer.unify_batch(pool, learned).is_ok()
    }

    /// The unique sealed Fn/FnMut implementation learns its argument,
    /// result and row types from the concrete function receiver. Use the
    /// same unification when a delayed goal's receiver becomes known.
    fn function_evidence(&mut self, tref: TraitRef) -> Option<Evidence> {
        let pool = self.pool();
        let known = &self.cx.names.known;
        let fn_mut = tref.trait_ == known.fn_mut_trait;
        if (tref.trait_ == known.fn_trait || fn_mut)
            && let Some(got) = self.fn_trait_args_of(tref.self_ty)
        {
            let want = pool.list_items(tref.args);
            let mark = self.infer.snapshot();
            let fits = got.len() == want.len()
                && got
                    .iter()
                    .zip(want)
                    .all(|(g, w)| self.infer.unify(pool, *g, *w).is_ok());
            if fits {
                return Some(Evidence::Builtin(if fn_mut {
                    BuiltinImpl::FnMut
                } else {
                    BuiltinImpl::Fn
                }));
            }
            self.infer.rollback(mark);
        }
        None
    }

    /// The clauses the associated-type bounds give each projection inside
    /// `t` ([`add_projection_bounds`]), added once per projection.
    pub(crate) fn add_projection_clauses(&mut self, t: Ty) {
        let pool = self.pool();
        // No projection reachable: nothing to add, and no walk (#1891).
        if !self.infer.may_hold(pool, t, holds::PROJECTION) {
            return;
        }
        let t = self.infer.resolve(pool, t);
        add_projection_bounds(self.cx.lookup, pool, &mut self.env, t);
    }

    /// Moves the checker to byte `at` of the module: the local declarations
    /// in scope, and the local impls it sees, are those whose extent holds
    /// it (`names.local-type.name`, `trait.impl.local.lookup`). Answers
    /// remembered under other impls are dropped.
    pub(crate) fn move_to(&mut self, at: u32) {
        self.at = at;
        let stretch = self.cx.locals.impl_stretch(at);
        if stretch != self.impl_stretch {
            self.impl_stretch = stretch;
            self.memo = BodyMemo::default();
            self.advice_memo = BodyMemo::default();
        }
    }

    /// Asks `goal` of the solver with the body's fuel. A goal that runs
    /// out of fuel stops the check (`out_of_fuel`), so no caller takes
    /// `OutOfFuel` for an answer.
    pub(crate) fn solve_goal(&mut self, goal: &Goal) -> StageResult<Answer> {
        match goal {
            Goal::Implements { tref, .. } => {
                self.add_projection_clauses(tref.self_ty);
                for &a in self.pool().list_items(tref.args) {
                    self.add_projection_clauses(a);
                }
            }
            Goal::Instantiations { self_ty, .. } => self.add_projection_clauses(*self_ty),
            Goal::Methods { receiver, .. } => self.add_projection_clauses(*receiver),
        }
        let view = self.cx.impls.hiding(self.unseen());
        let pool = self.pool();
        let decls = self.cx.decls(&mut self.inline);
        self.env.renew_key(self.cx.global);
        let mut scx = SolveCx {
            pool,
            env: &self.env,
            universe: self.cx.impls.universe,
            impls: Impls::Owned(&view),
            decls: &decls,
            body_memo: &mut self.memo,
            global: self.cx.global,
        };
        match self.cx.solver.solve(&mut scx, goal, &mut self.fuel)? {
            Answer::OutOfFuel => out_of_fuel(),
            answer => Ok(answer),
        }
    }

    /// The evidence of a goal that a compiler-supplied row (`crates/hd_check/DESIGN.md` (trait solver)
    /// §3.9) or a trait value's row (§9.3) answers, when one holds; `None`
    /// for a goal the impl tables decide.
    pub(crate) fn supplied_holds(&mut self, tref: TraitRef) -> StageResult<Option<Evidence>> {
        let pool = self.pool();
        let self_ty = self.resolved(tref.self_ty);
        if !self
            .cx
            .names
            .known
            .sealed()
            .answers_without_rows(tref.trait_)
            && !matches!(pool.get(self_ty), TyData::TraitValue { .. })
        {
            return Ok(None);
        }
        Ok(match self.solve(tref)? {
            Answer::Holds { evidence, .. } => Some(evidence),
            _ => None,
        })
    }

    // ------------------------------------------------------------ blocks

    /// A block's statements; with a wanted non-void type, the last
    /// expression statement is its value. Returns the tail and its type.
    pub(crate) fn block_value(
        &mut self,
        block: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Option<Ref>, Ty)> {
        self.scopes.push(HashMap::default());
        // The suite's local declarations end with it: the rest of the
        // enclosing statement is back where it started.
        let at = self.at;
        // A suite with registered cleanup is a cleanup scope
        // (`flow.cleanup.scopes`, `flow.auto-closing.statement`): a `Scope`
        // over its statements, whose suites are its cleanup entries. An
        // auto-closing call is known only after its callee is selected, so
        // open a speculative block and cancel its mark if no cleanup was
        // registered; cancellation leaves the emitted TIR unchanged.
        let written_cleanup = block.children().any(|c| c.kind() == SyntaxKind::UsingStmt);
        let sm = self.b.open_scope();
        let inner = self.b.open_block();
        self.cleanup_blocks.push(written_cleanup);
        let lines = self.lines(block, want);
        let cleanup = self.cleanup_blocks.pop().unwrap_or(written_cleanup);
        let r = match lines {
            Ok((tail, ty)) => {
                if cleanup {
                    let body = self.b.close_block(inner, tail, ty, block.index());
                    let scope = self.b.close_scope(sm, body, ty, block.index());
                    Ok((if tail.is_some() { Some(scope) } else { None }, ty))
                } else {
                    self.b.cancel_block(inner);
                    Ok((tail, ty))
                }
            }
            // An unsupported body is discarded with its builder. Nested
            // lowering may already have left block marks open, so only a
            // successfully lowered speculative block is cancelled here.
            Err(e) => Err(e),
        };
        self.scopes.pop();
        self.move_to(at);
        r
    }

    fn lines(&mut self, block: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Option<Ref>, Ty)> {
        let stmts: Vec<NodeRef<'_>> = block
            .children()
            .filter(|s| s.kind() != SyntaxKind::Error)
            .collect();
        let value = want != Some(Ty::VOID);
        let mut ty = Ty::VOID;
        let mut tail = None;
        let mut diverged = false;
        // Whether a listed diverging statement already ran in this suite:
        // every later statement is unreachable
        // (`flow.unreachable.def`, `flow.unreachable.infinite-loop`). It
        // is still checked (`flow.unreachable.checked`). Tools may request
        // these source reachability facts for `flow.unreachable.lint`.
        let mut dead = false;
        for (i, s) in stmts.iter().copied().enumerate() {
            let last = i + 1 == stmts.len();
            self.move_to(self.cx.src.span(s).lo);
            if dead && self.cx.source_facts.is_some() {
                self.tool_facts.unreachable.push(s.index());
            }
            if last && value && s.kind() == SyntaxKind::ExprStmt {
                let [e] = s.parts();
                // A function-body tail that is an `if` without `else` is
                // `missing-return-value`, so that `if` does not also
                // report `flow.if.value.else`. Any other tail expression
                // leaves the marker as it was.
                let tail_if = (e.kind() == SyntaxKind::IfExpr
                    && Src::child(e, SyntaxKind::ElseClause).is_none()
                    && self.fn_body == Some(block.index()))
                .then(|| e.index());
                let saved_tail = std::mem::replace(&mut self.fn_body_tail, tail_if);
                let value_diags = self.diags.mark();
                let checked = self.expr(e, want);
                self.fn_body_tail = saved_tail;
                let (r, t) = checked?;
                if self.fn_body == Some(block.index())
                    && !self.auto_closing_function
                    && self.diags.errors_since(value_diags) == 0
                {
                    self.check_auto_closing(r, t, e, || {
                        "an AutoClosing value can be returned only from an `@auto_closing` function"
                            .to_owned()
                    })?;
                }
                // A last expression that cannot complete is a statement.
                if self.infer.shallow(self.pool(), t) == Ty::NEVER {
                    diverged = true;
                    continue;
                }
                // `fn.body.value-less-fallthrough`: a body that ends in a
                // value-less statement such as an `if` without `else`.
                if let Some(w) = want
                    && self.fn_body == Some(block.index())
                    && self.infer.shallow(self.pool(), t) == Ty::VOID
                    && !matches!(
                        self.pool().get(self.infer.shallow(self.pool(), w)),
                        TyData::Infer(_)
                    )
                    && self.infer.shallow(self.pool(), w) != Ty::VOID
                {
                    let msg = format!("this path ends without a {} value", self.show(w));
                    self.err(Code::MissingReturnValue, s, &msg);
                    self.missing_else_fixes(s, w);
                    diverged = true;
                    continue;
                }
                let r = match want {
                    Some(w) => self.coerce(r, t, w, e, "result", ExpectPosition::General),
                    None => r,
                };
                tail = Some(r);
                ty = want.unwrap_or(t);
                continue;
            }
            let t = self.stmt(s, last && !value && self.fn_body == Some(block.index()))?;
            diverged |= t == Ty::NEVER;
            if matches!(
                s.kind(),
                SyntaxKind::ReturnStmt | SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt
            ) || self.infinite_loop(s)
            {
                dead = true;
            }
            if last && diverged {
                ty = Ty::NEVER;
            }
        }
        if value
            && tail.is_none()
            && !diverged
            && let Some(w) = want
        {
            let w = self.infer.shallow(self.pool(), w);
            if w != Ty::VOID && w != Ty::NEVER {
                let mut snap_ok = false;
                if matches!(self.pool().get(w), TyData::Infer(_)) {
                    snap_ok = self.infer.unify(self.pool(), w, Ty::VOID).is_ok();
                }
                if !snap_ok && self.fn_body == Some(block.index()) {
                    // `fn.body.value-less-fallthrough`, at the statement
                    // the body falls through from.
                    let at = stmts.last().copied().unwrap_or(block);
                    let msg = format!("this path ends without a {} value", self.show(w));
                    self.err(Code::MissingReturnValue, at, &msg);
                    self.missing_else_fixes(at, w);
                } else if !snap_ok && !Self::ends_in_return(block) {
                    let msg = format!("in result: expected {}, found void", self.show(w));
                    self.err(Code::TypeMismatch, block, &msg);
                }
            }
        }
        if diverged && tail.is_none() {
            ty = Ty::NEVER;
        }
        Ok((tail, ty))
    }

    /// Whether `s` is an infinite loop no `break` targets
    /// (`flow.unreachable.infinite-loop`): `while true`, or `while
    /// (true)`, whose body has no break. Mirrors the `flow.while.infinite`
    /// typing in `while_expr`.
    fn infinite_loop(&self, s: NodeRef<'_>) -> bool {
        let w = if s.kind() == SyntaxKind::WhileExpr {
            s
        } else if s.kind() == SyntaxKind::ExprStmt {
            match s.children().next() {
                Some(w) if w.kind() == SyntaxKind::WhileExpr => w,
                _ => return false,
            }
        } else {
            return false;
        };
        let Some(cond) = w.children().next() else {
            return false;
        };
        let Some(body) = Src::child(w, SyntaxKind::Block) else {
            return false;
        };
        self.infinite_while(cond, body)
    }

    pub(crate) fn infinite_while(&self, cond: NodeRef<'_>, body: NodeRef<'_>) -> bool {
        let mut lit = cond;
        while lit.kind() == SyntaxKind::ParenExpr {
            let Some(inner) = lit.children().next() else {
                return false;
            };
            lit = inner;
        }
        lit.kind() == SyntaxKind::LiteralExpr
            && self.cx.src.tkind(self.cx.src.first(lit)) == Some(TokenKind::KwTrue)
            && !Self::has_break(body)
    }

    /// Whether a block's last statement leaves (`return`, `panic`-like
    /// never calls already typed `never` are handled by `lines`).
    fn ends_in_return(block: NodeRef<'_>) -> bool {
        block.children().last().is_some_and(|s| {
            matches!(
                s.kind(),
                SyntaxKind::ReturnStmt | SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt
            )
        })
    }

    /// `flow.must-use.discard`: the `@must_use` line of the declaration of
    /// `t`, such as std's `Result[T, E]`, `T?` and `Suspend[T]`. One lookup
    /// of the type's item, whose attributes lowering read once.
    fn must_use(&self, t: Ty) -> Option<MustUse> {
        let pool = self.pool();
        match pool.get(self.infer.resolve(pool, t)) {
            TyData::Adt(AdtId::Declared(def), _) => {
                self.cx.lookup.item(def).and_then(Item::must_use)
            }
            _ => None,
        }
    }

    /// `flow.unused.must-use`: whether `t` is a suspension, `Suspend[T]`.
    fn is_suspension(&self, t: Ty) -> bool {
        let pool = self.pool();
        matches!(
            pool.get(self.infer.resolve(pool, t)),
            TyData::Adt(AdtId::Declared(def), _) if def == self.cx.names.known.suspend
        )
    }

    /// The `discarded-must-use-value` message for a discarded value of
    /// type `t` that `call` (a `@must_use` function) or `ty` (a `@must_use`
    /// type) makes must-use: each declared message is appended, the
    /// function's first (`flow.must-use.message`).
    fn discarded_message(
        &self,
        t: Ty,
        call: Option<(&Item, MustUse)>,
        ty: Option<MustUse>,
    ) -> String {
        let mut msg = match call {
            Some((item, _)) => format!(
                "the result of `{}` is discarded; handle it or write `_ := ...`",
                self.cx.names.text(item.name)
            ),
            None => format!(
                "a {} value is discarded; handle it or write `_ := ...`",
                self.show(t)
            ),
        };
        let messages = call.and_then(|(_, m)| m.message).into_iter();
        for text in messages.chain(ty.and_then(|m| m.message)) {
            msg.push_str(": ");
            msg.push_str(self.cx.names.text(text));
        }
        msg
    }

    /// One statement; its type is `never` when it cannot complete.
    pub(crate) fn stmt(&mut self, s: NodeRef<'_>, void_tail: bool) -> StageResult<Ty> {
        let span = self.cx.src.span(s);
        let open = self.open_params.len();
        let refs = self.ref_params.len();
        let waiting = self.pending.len();
        let outer = self.cur_stmt.replace(s.index());
        let r = self.stmt_node(s, void_tail).map_err(|e| e.at(span));
        self.cur_stmt = outer;
        // A literal class stays open across the statements of its body and
        // takes its default type where the body settles
        // (`types.literal.local.class.open`, `types.literal.local.statement`):
        // a later statement that meets a type decides it.
        self.close_open_params(open);
        self.close_ref_params(refs);
        if r.is_ok() {
            self.settle_waiting(waiting).map_err(|e| e.at(span))?;
        }
        r
    }

    /// Concrete trait-qualified calls for an ambiguous written member call.
    pub(crate) fn candidate_advice(
        &self,
        trait_: DefId,
        method: DefId,
        candidates: impl IntoIterator<Item = TyList>,
        node: NodeRef<'_>,
    ) -> String {
        let name = self
            .cx
            .lookup
            .item(method)
            .map_or("", |i| self.cx.names.text(i.name));
        let written = (|| {
            let callee = node.children().next()?;
            let mut field = callee;
            while matches!(
                field.kind(),
                SyntaxKind::SuspendExpr | SyntaxKind::TypeArgsExpr
            ) {
                field = field.children().next()?;
            }
            if field.kind() != SyntaxKind::FieldExpr {
                return None;
            }
            let recv = self.cx.src.span(field.children().next()?);
            let dot = self
                .cx
                .src
                .token_span(field.direct_token(&self.cx.src.parse.tokens, TokenKind::Dot)?);
            let callee = self.cx.src.span(callee);
            let args = self
                .cx
                .src
                .span(Src::child(node, SyntaxKind::ArgumentList)?);
            let text = self.cx.src.text;
            let args = text[args.lo as usize..args.hi as usize]
                .strip_prefix('(')?
                .strip_suffix(')')?;
            let receiver = &text[recv.lo as usize..recv.hi as usize];
            let args = if args.trim().is_empty() {
                receiver.to_owned()
            } else {
                format!("{receiver}, {args}")
            };
            Some((&text[dot.hi as usize..callee.hi as usize], args))
        })();
        let mut choices = Vec::new();
        if let Some((member, args)) = written {
            for types in candidates {
                let types = self
                    .pool()
                    .list_items(types)
                    .iter()
                    .map(|t| self.show(*t))
                    .collect::<Vec<_>>()
                    .join(", ");
                let trait_ = self.cx.names.display_name(trait_);
                let qualifier = if types.is_empty() {
                    trait_.to_owned()
                } else {
                    format!("{trait_}::[{types}]")
                };
                choices.push(format!("`{qualifier}::{member}({args})`"));
            }
        }
        choices.sort_stable();
        choices.dedup();
        if choices.is_empty() {
            format!(
                "write `{}::[..]::{name}(..)` to choose one",
                self.cx.names.display_name(trait_)
            )
        } else {
            format!("choose {}", choices.join(" or "))
        }
    }

    /// A call whose receiver is known at the end of the body but whose
    /// impl still waits: several instantiations of its trait fit it
    /// (`trait.resolve.many-apply`).
    fn ambiguous_call(&mut self, g: PendingGoal, method: DefId) -> StageResult<()> {
        let pool = self.pool();
        let node = self.cx.src.parse.tree.node(g.at);
        let self_ty = self.infer.resolve(pool, g.tref.self_ty);
        let goal = Goal::Instantiations {
            self_ty,
            trait_: g.tref.trait_,
        };
        let (shown, advice) = match self.solve_goal(&goal)? {
            Answer::Candidates(c) => {
                let shown = c
                    .iter()
                    .map(|c| {
                        self.show(pool.intern_ty(&TyData::TraitValue {
                            def: g.tref.trait_,
                            args: c.args,
                            bindings: vec![],
                        }))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let advice =
                    self.candidate_advice(g.tref.trait_, method, c.iter().map(|c| c.args), node);
                (shown, advice)
            }
            _ => (
                self.cx.names.display_name(g.tref.trait_).to_owned(),
                self.candidate_advice(g.tref.trait_, method, [], node),
            ),
        };
        let msg = format!("{}: {shown} fit this call: {advice}", self.show(self_ty));
        self.err(Code::AmbiguousMethod, node, &msg);
        Ok(())
    }

    /// A member asked of a value whose type a waiting call or projection
    /// goal fixes: that goal's receiver takes its literal defaults now, as
    /// a literal receiver does, and the goal is solved again for what it
    /// learns. A failure is reported where the goal settles. Whether `t`
    /// is known now.
    pub(crate) fn learn_waiting(&mut self, t: Ty) -> StageResult<bool> {
        let pool = self.pool();
        let root = self.infer.shallow(pool, t);
        let fixes = |me: &Self, g: &PendingGoal| match g.kind {
            Waiting::Bound { .. } => false,
            Waiting::Call { .. } => pool
                .list_items(g.tref.args)
                .iter()
                .any(|a| me.infer.shallow(pool, *a) == root),
            Waiting::Project { var, .. } => me.infer.shallow(pool, var) == root,
        };
        let goals: Vec<PendingGoal> = self
            .pending
            .iter()
            .filter(|g| fixes(self, g))
            .copied()
            .collect();
        if goals.is_empty() {
            // A type only bounds know takes its `@literal_default` now,
            // as the member needs it (`annot.literal-default.fallback`).
            self.take_literal_defaults(Some(root));
            return Ok(!matches!(
                pool.get(self.infer.shallow(pool, t)),
                TyData::Infer(_)
            ));
        }
        let here = self.at;
        for g in goals {
            let _ = self.zonk(g.tref.self_ty);
            self.settle_goal(g, Defaults::None, false)?;
        }
        self.move_to(here);
        Ok(!matches!(
            pool.get(self.infer.shallow(pool, t)),
            TyData::Infer(_)
        ))
    }

    /// Where inference ends with types still unknown: one that waiting
    /// goals bound only by traits with the same `@literal_default`
    /// implementation takes that implementation's target, its parameters
    /// left to inference (`annot.literal-default.fallback`), as Haskell's
    /// `default` declarations pick a type for an ambiguous class
    /// constraint. Two traits with different defaults pick none. With
    /// `only`, that type alone.
    fn take_literal_defaults(&mut self, only: Option<Ty>) {
        let pool = self.pool();
        // Each unknown type's default, `None` where its traits disagree.
        let mut picks: Vec<(Ty, Option<(DefId, Ty)>)> = Vec::new();
        for g in self.pending.clone() {
            let root = self.infer.shallow(pool, g.tref.self_ty);
            if !matches!(pool.get(root), TyData::Infer(_)) || only.is_some_and(|o| o != root) {
                continue;
            }
            let Some((imp, target, _)) = self.literal_default(g.tref.trait_) else {
                continue;
            };
            match picks.iter_mut().find(|(r, _)| *r == root) {
                Some((_, pick)) => {
                    if pick.is_some_and(|(p, _)| p != imp) {
                        *pick = None;
                    }
                }
                None => picks.push((root, Some((imp, target)))),
            }
        }
        for (root, pick) in picks {
            if let Some((_, target)) = pick {
                // A fresh variable takes any target.
                let _ = self.infer.unify(pool, root, target);
            }
        }
    }

    /// The types that the call and projection goals pending since
    /// `waiting` fix: the trait's arguments and the projections.
    fn waiting_results(&self, waiting: usize) -> Vec<Ty> {
        let pool = self.pool();
        let mut out = Vec::new();
        for g in self.pending.get(waiting..).unwrap_or_default() {
            match g.kind {
                Waiting::Bound { .. } => {}
                Waiting::Call { .. } => out.extend(
                    pool.list_items(g.tref.args)
                        .iter()
                        .map(|a| self.infer.shallow(pool, *a)),
                ),
                Waiting::Project { var, .. } => out.push(self.infer.shallow(pool, var)),
            }
        }
        out
    }

    /// Where a body settles: a class that met the result of a call or
    /// projection whose impl waits takes that result's type once the impl
    /// is chosen, so the other classes take their defaults first, which
    /// may choose it (`types.literal.local.obligation`).
    fn settle_held_literals(&mut self) -> StageResult<()> {
        let held = self.waiting_results(0);
        if held.is_empty() {
            return Ok(());
        }
        self.close_literals_but(0, &held);
        self.settle_waiting(0)
    }

    /// The call and projection goals that waited since `waiting`, solved
    /// again after their statement, which may have decided what they wait
    /// on; one that still waits, as on an open literal class, is solved
    /// again at the end of the body (`types.literal.local.obligation`).
    pub(crate) fn settle_waiting(&mut self, waiting: usize) -> StageResult<()> {
        if !self
            .pending
            .get(waiting..)
            .is_some_and(|p| p.iter().any(|g| !matches!(g.kind, Waiting::Bound { .. })))
        {
            return Ok(());
        }
        let here = self.at;
        let goals = self.pending.split_off(waiting);
        for g in goals {
            if matches!(g.kind, Waiting::Bound { .. })
                || !self.settle_goal(g, Defaults::None, true)?
            {
                self.pending.push(g);
            }
        }
        self.move_to(here);
        Ok(())
    }

    /// Solves a goal that waited for inference, with the local impls known
    /// where it arose; `Ok(false)` when it still waits. At the end of the
    /// body its literals take their defaults first, as `defaults` says. A
    /// call or projection goal that holds learns what it fixes: the
    /// trait's arguments, and the projection's type. A goal that fails is
    /// `unsatisfied-trait-bound`, reported by its call or bound only, and
    /// only when `report`.
    fn settle_goal(
        &mut self,
        mut g: PendingGoal,
        defaults: Defaults,
        report: bool,
    ) -> StageResult<bool> {
        if g.operand.0 != NONE
            && let Some(report) = &mut g.report
            && report.cause.is_none()
        {
            // A known cause belongs to the original use, not a later store.
            // Only a previously unknown result may learn its producer's cause.
            report.cause = self.report_origins.value(g.operand);
        }
        let pool = self.pool();
        let tref = if defaults == Defaults::None {
            g.tref
        } else {
            let self_ty = self.zonk(g.tref.self_ty);
            if pool.has_poison(self_ty) {
                return Ok(true);
            }
            // A bound's unknown arguments are poison; a call's arguments
            // stay open for what the goal learns.
            let args = if matches!(g.kind, Waiting::Bound { .. }) {
                self.zonk_list(g.tref.args)
            } else {
                if defaults == Defaults::All {
                    self.zonk_list(g.tref.args);
                }
                g.tref.args
            };
            TraitRef {
                trait_: g.tref.trait_,
                self_ty,
                args,
            }
        };
        let resolve = |me: &mut Self, t: Ty| {
            let t = me.infer.resolve(pool, t);
            me.norm_ty(t)
        };
        let self_ty = resolve(self, tref.self_ty);
        let args: Vec<Ty> = pool
            .list_items(tref.args)
            .iter()
            .map(|a| resolve(self, *a))
            .collect();
        let tref = TraitRef {
            trait_: tref.trait_,
            self_ty,
            args: pool.list(&args),
        };
        let node = self.cx.src.parse.tree.node(g.at);
        self.move_to(self.cx.src.span(node).lo);
        if self.function_evidence(tref).is_some() {
            return Ok(true);
        }
        let answer = self.solve(tref)?;
        if !self.learn_goal_arguments(&answer) {
            if report && !matches!(g.kind, Waiting::Project { .. }) {
                let msg = self.bound_message(tref, g.tref, node);
                let code = match g.kind {
                    Waiting::Bound { code, .. } => code,
                    _ => Code::UnsatisfiedTraitBound,
                };
                let code = self.bound_code(tref.trait_, code);
                self.err(code, node, &msg);
            }
            return Ok(true);
        }
        if let Answer::Holds { obligations, .. } = &answer
            && let Some(source) = g.region_source.filter(|_| !obligations.is_empty())
        {
            self.region_uses
                .push((node.index(), source, tref, obligations.clone()));
        }
        match ProofAnswer::try_from(answer)? {
            ProofAnswer::Holds { learned, .. } => {
                // The canonical values were applied once above, including
                // bounds whose literals waited until this settlement.
                drop(learned);
                if matches!(g.kind, Waiting::Bound { .. }) {
                    return Ok(true);
                }
                if let Waiting::Project { assoc, var, site } = g.kind {
                    let self_ty = self.infer.resolve(pool, tref.self_ty);
                    let args: Vec<Ty> = pool
                        .list_items(tref.args)
                        .iter()
                        .map(|a| self.infer.resolve(pool, *a))
                        .collect();
                    let proj = pool.intern_ty(&TyData::Assoc {
                        assoc,
                        trait_: tref.trait_,
                        self_ty,
                        args: pool.list(&args),
                    });
                    let got = self.normalize_deep(proj)?;
                    if matches!(pool.get(got), TyData::Assoc { .. }) && defaults != Defaults::All {
                        return Ok(false);
                    }
                    if self.infer.unify(pool, var, got).is_err() && report {
                        let msg = match site {
                            ProjectSite::Result => format!(
                                "in result: expected {}, found {}",
                                self.show(var),
                                self.show(got)
                            ),
                            ProjectSite::Argument => format!(
                                "in argument: expected {} for {}, found {}",
                                self.show(got),
                                self.show(proj),
                                self.show(var)
                            ),
                        };
                        self.err(Code::TypeMismatch, node, &msg);
                    }
                }
                Ok(true)
            }
            ProofAnswer::Fails(info) => {
                self.check_receiver_report(&mut g.report, &mut g.operand, &info);
                if self.has_poisoned_impl(tref.self_ty) {
                    return Ok(true);
                }
                // A definite producer failure establishes the result's cause
                // before duplicate suppression; Holds/Stalled never do this.
                if g.result.0 != NONE
                    && let Some(cause) = g.report.and_then(|r| r.cause)
                {
                    self.report_origins
                        .set_value(g.result, Some(cause), self.open_trials != 0);
                }
                if report && !matches!(g.kind, Waiting::Project { .. }) {
                    let report_root = g.report.map(|r| {
                        let root = if let Some(cause) = r.cause {
                            cause.root
                        } else if r.root == g.tref.self_ty {
                            tref.self_ty
                        } else {
                            r.root
                        };
                        // A deferred leaf no longer contains its failed receiver.
                        // Resolve that receiver once here, on this error path,
                        // using the ordinary inference cache before key lookup.
                        if matches!(
                            r.kind,
                            BoundReportKind::Dependent | BoundReportKind::ImplPrerequisite
                        ) {
                            self.infer.resolve(pool, root)
                        } else {
                            root
                        }
                    });
                    let key = report_root.and_then(|root| {
                        self.failed_bound_key(root, &info, g.report.and_then(|r| r.cause))
                    });
                    if g.report.is_some_and(|r| r.kind != BoundReportKind::Primary)
                        && key.is_some_and(|key| self.reported_bounds.contains(&key))
                    {
                        return Ok(true);
                    }
                    let (msg, failed_trait) = if let Waiting::Bound {
                        method,
                        context_bound,
                        ..
                    } = g.kind
                        && method != DefId::NONE
                    {
                        let name = self.cx.lookup.item(method).map_or_else(
                            || self.cx.names.display_name(method).to_owned(),
                            |item| self.cx.names.text(item.name).to_owned(),
                        );
                        (
                            self.failed_method_message(
                                &name,
                                g.report.map_or(tref.self_ty, |report| report.root),
                                tref.self_ty,
                                context_bound,
                            ),
                            tref.trait_,
                        )
                    } else if g
                        .report
                        .is_some_and(|r| r.kind == BoundReportKind::Constructor)
                        && !info.chain.is_empty()
                    {
                        (self.bound_failure_leaf(&info), info.leaf.trait_)
                    } else {
                        (self.bound_message(tref, g.tref, node), tref.trait_)
                    };
                    let code = match g.kind {
                        Waiting::Bound { code, .. } => code,
                        _ => Code::UnsatisfiedTraitBound,
                    };
                    let code = self.bound_code(failed_trait, code);
                    self.err(code, node, &msg);
                    let key = key.or_else(|| {
                        report_root.and_then(|root| {
                            self.failed_bound_key(root, &info, g.report.and_then(|r| r.cause))
                        })
                    });
                    if g.report.is_some_and(|r| {
                        matches!(
                            r.kind,
                            BoundReportKind::Primary | BoundReportKind::Constructor
                        ) || r.cause.is_some()
                    }) && let Some(key) = key
                    {
                        self.reported_bounds.insert(key);
                    }
                }
                Ok(true)
            }
            ProofAnswer::Stalled => Ok(false),
            ProofAnswer::TooLarge => {
                if report {
                    self.marker_too_large(tref, node);
                }
                Ok(true)
            }
            ProofAnswer::Overflow => {
                if report {
                    self.bound_depth_error(tref, node);
                }
                Ok(true)
            }
        }
    }

    /// `types.literal.local.class.open`: a literal class of a top-level
    /// statement, a body of its own, that met no type by its end takes its
    /// default type. A function or closure body's classes take theirs where
    /// the body settles. A class that reached a result join or the values
    /// of an enclosing loop stays open until the join
    /// (`types.literal.local.form.join-open`).
    pub(crate) fn close_literals(&mut self, start: usize) {
        self.close_literals_but(start, &[]);
    }

    /// [`Self::close_literals`] but for the classes of `held`, which are
    /// [`InferTable::shallow`] types.
    fn close_literals_but(&mut self, start: usize, held: &[Ty]) {
        let pool = self.pool();
        let joins: Vec<Ty> = self
            .rets
            .iter()
            .chain(self.loops.iter().filter_map(|(_, r)| r.as_ref()))
            .map(|r| self.infer.shallow(pool, *r))
            .collect();
        for (t, k) in self.infer.open_literals_since(pool, start) {
            let root = self.infer.shallow(pool, t);
            if joins.contains(&root) || held.contains(&root) {
                continue;
            }
            if let Some(d) = k.literal_default() {
                self.note_fallback(t, k);
                let _ = self.infer.unify(pool, t, d);
            }
        }
    }

    /// `t` with each open literal class inside it settled to its default
    /// type, for a use that needs the type where it is written, as a
    /// requirement key does (`types.literal.local.method`). Other
    /// variables stay open.
    pub(crate) fn settle_literals_in(&mut self, t: Ty) -> Ty {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if !pool.has_infer(t) {
            return t;
        }
        let settled = hd_types::TyMap::ty(&mut LiteralDefaults(self), t);
        if settled != t {
            let _ = self.infer.unify(pool, t, settled);
        }
        settled
    }

    /// Notes that the unbound literal class of `t` is about to take its
    /// default, when that is `usize` (`flow.panic.report.fallback`).
    pub(crate) fn note_fallback(&mut self, t: Ty, kind: VarKind) {
        if kind == VarKind::IntLit {
            let pool = self.pool();
            let root = self.infer.shallow(pool, t);
            if let Some(class) = self.infer.class_of(pool, root) {
                self.fell_back.insert(class);
            }
        }
    }

    /// Declaration identity for the core void-tail exception to debug calls.
    /// Read the selected callee recorded in TIR, never reconstruct it from the
    /// source spelling: a temporary receiver's `.debug` is a method call even
    /// though its last path segment has the prelude function's name.
    fn selected_item_callee(&self, e: NodeRef<'_>, result: Ref) -> Option<DefId> {
        let call = match e.kind() {
            SyntaxKind::CallExpr => e,
            SyntaxKind::TrailingCallExpr => e
                .children()
                .find(|c| c.kind() == SyntaxKind::CallExpr)
                .unwrap_or(e),
            SyntaxKind::ParenExpr => {
                return e
                    .children()
                    .next()
                    .and_then(|inner| self.selected_item_callee(inner, result));
            }
            _ => return None,
        };
        let inst = result.as_inst()?;
        let i = inst.0 as usize;
        let body = self.b.body();
        if body.syn.get(i) != Some(&call.index()) || !body.tags.get(i).is_some_and(|t| t.is_call())
        {
            return None;
        }
        let data = body.data.get(i)?;
        let callee = Callee::from_words(body.record(data[0]))?;
        match callee {
            Callee::Item { def, .. } => Some(def),
            Callee::TraitMethod { .. } => None,
        }
    }

    /// The call node an expression statement may use as its direct
    /// `@auto_closing` call, through parentheses or trailing-block syntax.
    fn statement_call_node(e: NodeRef<'_>) -> Option<hd_base::NodeIdx> {
        match e.kind() {
            SyntaxKind::CallExpr => Some(e.index()),
            SyntaxKind::TrailingCallExpr => Some(
                e.children()
                    .find(|c| c.kind() == SyntaxKind::CallExpr)
                    .unwrap_or(e)
                    .index(),
            ),
            SyntaxKind::ParenExpr => e.children().next().and_then(Self::statement_call_node),
            _ => None,
        }
    }

    /// Whether the bare name `name` resolves to the expected declaration
    /// at `at`: no local, global or earlier REPL binding shadows it.
    pub(crate) fn standard_name(&self, name: &str, def: DefId, at: u32) -> bool {
        let sym = self.cx.names.syms.intern(name);
        let init = self.cx.init.borrow();
        if self.find_local(sym).is_some()
            || self.cx.locals.at(sym, at).is_some()
            || init.globals.contains_key(&sym)
            || init.earlier.contains_key(&sym)
        {
            return false;
        }
        self.cx.scope_at(at).lookup(sym).is_some_and(|binding| {
            binding.kind == hd_resolve::BindingKind::Item && DefId::from_raw(binding.value) == def
        })
    }

    fn stmt_node(&mut self, s: NodeRef<'_>, void_tail: bool) -> StageResult<Ty> {
        self.charge()?;
        let kids = s.kids();
        match s.kind() {
            SyntaxKind::ExprStmt => {
                let Some(e) = kids.first() else {
                    return Ok(Ty::VOID);
                };
                self.stmt_binding = (e.kind() == SyntaxKind::BindingExpr).then(|| e.index());
                // A REPL input's value is shown, not discarded. A place
                // whose value does not copy shows through a reference to
                // it, so the binding it names stays as it was for the
                // inputs that follow.
                if self.shown.is_some_and(|(at, _)| at == s.index()) {
                    use crate::refs::{Operand, PlaceUse};
                    let shown = match self.place_of(*e, None, PlaceUse::Ref)? {
                        Some(Operand::Place(p)) => {
                            let t = self.resolved(self.infer.resolve(self.pool(), p.ty));
                            if self.copies(t) {
                                let (value, ty) = self.read_place(&p, *e);
                                Some(ReplValue::of(value, ty))
                            } else {
                                let ty = self.ref_ty(t, false, false);
                                let value = self.make_ref(&p, false, ty, *e);
                                Some(ReplValue {
                                    value,
                                    ty,
                                    shown: t,
                                })
                            }
                        }
                        Some(Operand::Value(value, ty)) => Some(ReplValue::of(value, ty)),
                        None => None,
                    };
                    self.shown = Some((s.index(), shown));
                    let never = shown.is_some_and(|s| s.shown == Ty::NEVER);
                    return Ok(if never { Ty::NEVER } else { Ty::VOID });
                }
                let direct_call = Self::statement_call_node(*e);
                let saved_auto = std::mem::replace(&mut self.auto_closing_statement, direct_call);
                let effect_start = self.cx.source_facts.as_ref().map(|_| self.b.body().len());
                let checked = self.expr(*e, Some(Ty::VOID));
                self.auto_closing_statement = saved_auto;
                let (result, t) = checked?;
                let t = self.infer.shallow(self.pool(), t);
                let selected = self.selected_item_callee(*e, result);
                let callee_attrs = selected
                    .and_then(|def| self.cx.lookup.item(def))
                    .and_then(|item| Some((item, item.fn_attrs()?)));
                let auto_closing = callee_attrs.is_some_and(|(_, a)| a.auto_closing);
                // `flow.must-use.discard`, `flow.must-use.call`: an
                // `@auto_closing` call's result is registered, not discarded.
                let (call_must_use, type_must_use) = if auto_closing {
                    (None, None)
                } else {
                    (
                        callee_attrs.and_then(|(item, a)| Some((item, a.must_use?))),
                        self.must_use(t),
                    )
                };
                let must_use = call_must_use.is_some() || type_must_use.is_some();
                if auto_closing && !matches!(t, Ty::NEVER | Ty::POISON) {
                    self.register_auto_closing(result, t, *e)?;
                }
                // `fn.body.void-final`: a `void` function rejects a
                // non-`void` final expression. An omitted result is
                // inferred, never `void` by declaration, and poison
                // already reported. A must-use value and a `debug` call
                // have their own discard rules.
                let void_value = void_tail
                    && !self.result_omitted
                    && t != Ty::VOID
                    && t != Ty::NEVER
                    && !self.pool().has_poison(t)
                    && !must_use
                    && !auto_closing;
                let prelude_debug = selected == Some(self.cx.names.known.debug_fn);
                if void_value && !prelude_debug {
                    let open = matches!(self.pool().get(t), TyData::Infer(_))
                        && !matches!(
                            self.infer.kind_of(self.pool(), t),
                            Some(VarKind::IntLit | VarKind::SignedIntLit | VarKind::FloatLit)
                        );
                    if !open {
                        let msg = format!("in result: expected void, found {}", self.show(t));
                        self.err(Code::TypeMismatch, *e, &msg);
                    }
                }
                if must_use && !matches!(t, Ty::NEVER | Ty::POISON) {
                    let msg = self.discarded_message(t, call_must_use, type_must_use);
                    self.err(Code::DiscardedMustUseValue, *e, &msg);
                }
                if let Some(start) = effect_start {
                    let unbound_disposable =
                        !auto_closing && self.implements_disposal_protocol(t)?;
                    let bare_debug = prelude_debug
                        && e.kind() == SyntaxKind::CallExpr
                        && e.children()
                            .next()
                            .is_some_and(|callee| callee.kind() == SyntaxKind::NameExpr);
                    let at = self.cx.src.span(*e).lo;
                    self.tool_facts
                        .discarded
                        .push(crate::comparison::DiscardedExpression {
                            node: e.index(),
                            effect_free: !void_tail && t != Ty::VOID,
                            rows: start..self.b.body().len(),
                            selected,
                            prelude_debug,
                            unbound_disposable,
                            standard_debug: bare_debug
                                && self.standard_name("debug", self.cx.names.known.debug_fn, at),
                            standard_dbg: bare_debug
                                && self.standard_name("dbg", self.cx.names.known.dbg, at),
                        });
                }
                return Ok(if t == Ty::NEVER { Ty::NEVER } else { Ty::VOID });
            }
            SyntaxKind::LetStmt => self.let_stmt(s)?,
            SyntaxKind::UsingStmt => self.using_stmt(s)?,
            SyntaxKind::DiscardStmt => {
                if let Some(e) = kids.last() {
                    self.expr(*e, None)?;
                }
            }
            SyntaxKind::AssignmentStmt => self.assign(s)?,
            SyntaxKind::ReturnStmt => {
                // `flow.return.outside`: the module init body is not a
                // function, at any nesting depth; a closure or local
                // function pushes its own result type.
                if self.module_init.is_some() && self.rets.len() == 1 {
                    self.err(
                        Code::ReturnOutsideFunction,
                        s,
                        "`return` needs a function or closure",
                    );
                    return Ok(Ty::NEVER);
                }
                let ret = *self.rets.top();
                let r = if let Some(e) = kids.first() {
                    let value_diags = self.diags.mark();
                    let (r, t) = self.expr(*e, Some(ret))?;
                    if !(self.auto_closing_function && self.rets.len() == 1)
                        && self.diags.errors_since(value_diags) == 0
                    {
                        self.check_auto_closing(r, t, *e, ||
                            "an AutoClosing value can be returned only from an `@auto_closing` function".to_owned(),
                        )?;
                    }
                    self.coerce(r, t, ret, *e, "return", ExpectPosition::General)
                } else {
                    if self.strict_rets.contains(&ret) {
                        self.coerce(
                            Ref(NONE),
                            Ty::VOID,
                            ret,
                            s,
                            "return",
                            ExpectPosition::General,
                        );
                    }
                    Ref(NONE)
                };
                let r = self.public_exit(r, ret, s);
                self.b.emit(Tag::Return, r.0, NONE, Ty::NEVER, s.index());
                return Ok(Ty::NEVER);
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                let Some((lp, bt)) = self.loops.last().copied() else {
                    self.err(Code::BreakOutsideLoop, s, "break-outside-loop");
                    return Ok(Ty::NEVER);
                };
                if s.kind() == SyntaxKind::ContinueStmt {
                    self.b
                        .emit(Tag::Continue, lp.0.raw(), NONE, Ty::NEVER, s.index());
                    return Ok(Ty::NEVER);
                }
                let v = match (kids.first(), bt) {
                    (Some(e), Some(want)) => {
                        let (r, t) = self.expr(*e, Some(want))?;
                        self.coerce(r, t, want, *e, "break value", ExpectPosition::General)
                            .0
                    }
                    (Some(e), None) => {
                        self.err(
                            Code::BreakValueContext,
                            *e,
                            "only a loop with `else` takes a `break` value",
                        );
                        NONE
                    }
                    (None, Some(_)) => {
                        self.err(
                            Code::BreakValueContext,
                            s,
                            "a loop with `else` needs a `break` value",
                        );
                        NONE
                    }
                    (None, None) => NONE,
                };
                self.b.emit(Tag::Break, lp.0.raw(), v, Ty::NEVER, s.index());
                return Ok(Ty::NEVER);
            }
            SyntaxKind::StructDecl
            | SyntaxKind::EnumDecl
            | SyntaxKind::TraitDecl
            | SyntaxKind::TypeDecl
            | SyntaxKind::ImplDecl => self.local_decl(s)?,
            // The parser builds no other statement: a `FnDecl`.
            _ => self.local_fn(s)?,
        }
        Ok(Ty::VOID)
    }

    /// A whole-name assignment requires `let`, without granting field mutation.
    fn reassignable_binding_fix(&mut self, local: LocalId) {
        let syn = self.b.body_mut().local_syn[local.idx()];
        let tree = &self.cx.src.parse.tree;
        if syn == hd_base::NodeIdx::NONE || syn.raw() < 2 || syn.idx() >= tree.len() {
            return;
        }
        let ty = self.b.local_ty(local);
        if matches!(
            self.pool().get(self.infer.resolve(self.pool(), ty)),
            TyData::Fn { .. }
        ) {
            return;
        }
        let pattern = tree.node(syn);
        // Nodes are in preorder, and both wrappers must own their first child.
        let binding = tree.node(hd_base::NodeIdx::from_raw(syn.raw() - 1));
        let statement = tree.node(hd_base::NodeIdx::from_raw(syn.raw() - 2));
        if pattern.kind() != SyntaxKind::BindingPattern
            || binding.kind() != SyntaxKind::BindingExpr
            || statement.kind() != SyntaxKind::ExprStmt
            || binding.children().next().map(NodeRef::index) != Some(syn)
            || statement.children().next().map(NodeRef::index) != Some(binding.index())
        {
            return;
        }
        let Some(rhs) = binding.children().nth(1) else {
            return;
        };
        if matches!(
            rhs.kind(),
            SyntaxKind::ClosureExpr | SyntaxKind::BindingExpr
        ) {
            return;
        }
        // Bound the work repeated for each failed assignment to this binding.
        for (index, node) in rhs.descendants().enumerate() {
            if index == 64
                || matches!(
                    node.kind(),
                    SyntaxKind::ClosureExpr | SyntaxKind::BindingExpr
                )
            {
                return;
            }
        }
        let Some(operator) = binding.direct_token(&self.cx.src.parse.tokens, TokenKind::ColonEq)
        else {
            return;
        };
        let span = self.cx.src.span(pattern);
        self.diags.add_fix(
            "declare the reassigned name with `let`",
            hd_diag::FixSafety::Exact,
            &[
                (span.before(), "let "),
                (self.cx.src.token_span(operator), "="),
            ],
        );
    }

    /// `x = e`, `x op= e`, `a.f = e`, `a[i] = e`, `v() = e`, `(p, q) = e`.
    fn assign(&mut self, s: NodeRef<'_>) -> StageResult<()> {
        // The parser builds the target, the operator, then the value.
        let [lhs, rhs] = s.parts();
        let op_tok = hd_base::TokenIdx::from_raw(self.cx.src.last(lhs).raw() + 1);
        let op = self.cx.src.parse.tokens.kind(op_tok);
        let compound = (op != TokenKind::Eq).then_some(op);
        match (lhs.kind(), compound) {
            (SyntaxKind::TupleExpr, None) => self.tuple_assign(lhs, rhs, s),
            // `expr.assign.tuple.no-compound`.
            (SyntaxKind::TupleExpr, Some(_)) => {
                let msg = "a compound assignment changes one place, not a tuple of places";
                self.err(Code::InvalidAssignmentTarget, lhs, msg);
                self.expr(rhs, None).map(drop)
            }
            _ => self.assign_to(lhs, rhs, compound, s),
        }
    }

    /// `(p, q) = e` (`expr.assign.tuple.order`): `e` first, then `p = e.0`
    /// and `q = e.1` in order, each an ordinary assignment whose value is
    /// already computed. A tuple literal's elements are those values, so
    /// no tuple is built.
    fn tuple_assign(
        &mut self,
        lhs: NodeRef<'_>,
        rhs: NodeRef<'_>,
        s: NodeRef<'_>,
    ) -> StageResult<()> {
        let mut parts = Vec::new();
        self.assigned_parts(lhs, rhs, None, &mut parts)?;
        for (leaf, node, value) in parts {
            // `_` skips its element, which is dropped unused.
            if leaf.kind() == SyntaxKind::PlaceholderExpr {
                continue;
            }
            self.assigned_part = Some((node.index(), value));
            let stored = self.assign_to(leaf, node, None, s);
            self.assigned_part = None;
            stored?;
        }
        Ok(())
    }

    /// The value each leaf of the tuple target `lhs` stores, in leaf order,
    /// with the node it comes from: an element of the tuple literal `rhs`
    /// checked against its leaf's type, else an element of `rhs`'s value.
    fn assigned_parts<'n>(
        &mut self,
        lhs: NodeRef<'n>,
        rhs: NodeRef<'n>,
        value: Option<(Ref, Ty)>,
        out: &mut Vec<(NodeRef<'n>, NodeRef<'n>, (Ref, Ty))>,
    ) -> StageResult<()> {
        let leaves: Vec<NodeRef<'n>> = lhs.children().collect();
        if value.is_none()
            && rhs.kind() == SyntaxKind::TupleExpr
            && rhs.children().count() == leaves.len()
            && rhs.children().all(|e| e.kind() != SyntaxKind::SpreadExpr)
        {
            for (leaf, e) in leaves.into_iter().zip(rhs.children()) {
                if leaf.kind() == SyntaxKind::TupleExpr {
                    self.assigned_parts(leaf, e, None, out)?;
                } else {
                    let want = self.peek_place_ty(leaf);
                    out.push((leaf, e, self.expr(e, want)?));
                }
            }
            return Ok(());
        }
        let (r, t) = if let Some(v) = value {
            v
        } else {
            let want = self.tuple_target_ty(lhs);
            self.expr(rhs, want)?
        };
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, t));
        let elems = match pool.product_parts(t) {
            Some((elems, None)) if elems.len() == leaves.len() => elems.to_vec(),
            // `expr.assign.tuple.type`.
            found => {
                let found = match found {
                    _ if matches!(t, Ty::NEVER | Ty::POISON) => return Ok(()),
                    Some((elems, None)) => format!("a tuple of {} elements", elems.len()),
                    _ => self.show(t),
                };
                let msg = format!(
                    "this assignment takes a tuple of {} elements, found {found}",
                    leaves.len()
                );
                self.err(Code::TypeMismatch, rhs, &msg);
                return Ok(());
            }
        };
        for ((k, leaf), et) in (0u32..).zip(leaves).zip(elems) {
            if leaf.kind() == SyntaxKind::PlaceholderExpr {
                continue;
            }
            let er = self.b.field(r, k, ReadMode::Use, et, rhs.index());
            if leaf.kind() == SyntaxKind::TupleExpr {
                self.assigned_parts(leaf, rhs, Some((er, et)), out)?;
            } else {
                out.push((leaf, rhs, (er, et)));
            }
        }
        Ok(())
    }

    /// The tuple of the types of `lhs`'s leaves, when each one's is known
    /// without checking it.
    fn tuple_target_ty(&self, lhs: NodeRef<'_>) -> Option<Ty> {
        let elems = lhs
            .children()
            .map(|leaf| match leaf.kind() {
                SyntaxKind::TupleExpr => self.tuple_target_ty(leaf),
                _ => self.peek_place_ty(leaf),
            })
            .collect::<Option<Vec<Ty>>>()?;
        let pool = self.pool();
        Some(pool.product(pool.list(&elems), None))
    }

    /// `lhs = rhs` or `lhs op= rhs` for one place `lhs`.
    fn assign_to(
        &mut self,
        lhs: NodeRef<'_>,
        rhs: NodeRef<'_>,
        compound: Option<TokenKind>,
        s: NodeRef<'_>,
    ) -> StageResult<()> {
        if lhs.kind() == SyntaxKind::DerefExpr {
            return self.deref_assign(lhs, rhs, compound, s);
        }
        match lhs.kind() {
            SyntaxKind::NameExpr => {
                let name = self.sym_of(lhs);
                // The module's own binding, else an earlier REPL input's
                // (`cli.repl.declarations.bindings`).
                let global = {
                    let init = self.cx.init.borrow();
                    init.globals
                        .get(&name)
                        .map(crate::init::Global::binding)
                        .or_else(|| init.earlier.get(&name).copied())
                };
                if self.find_local(name).is_none() && self.imported_write(name, lhs) {
                    return Ok(());
                }
                if self.find_local(name).is_none()
                    && let Some(crate::init::InputBinding { def, ty, short, .. }) = global
                {
                    // A mutable top-level binding: `Store [@def] v`.
                    if short {
                        let msg = format!(
                            "`{}` is bound with `:=`; use `let` to reassign it",
                            self.cx.names.text(name)
                        );
                        self.err(Code::NonReassignableBinding, lhs, &msg);
                    }
                    let v = match compound {
                        None => {
                            let (r, t) = self.stored_expr(rhs, Some(ty), "in this binding")?;
                            self.coerce(r, t, ty, rhs, "assignment", ExpectPosition::General)
                        }
                        // `x op= e` reads `x` as a name expression does.
                        Some(k) => {
                            let (cur, _) = self.expr(lhs, Some(ty))?;
                            self.compound(k, cur, ty, rhs, s)?
                        }
                    };
                    self.fact_write(def);
                    self.global_values.push(v);
                    self.store_global(def, ty, v, s.index());
                    return Ok(());
                }
                let Some((l, depth)) = self.find_local(name) else {
                    let text = self.cx.names.text(name).to_owned();
                    if !self.is_poison_name(&text) {
                        self.unknown_name(&text, lhs, crate::call::NameUse::Binding);
                    }
                    return Ok(());
                };
                let flags = self.b.body_mut().local_flags[l.idx()];
                let refused = self.diags.len();
                if self.using_locals.contains(l) {
                    let msg = format!(
                        "`{}` is bound with `using`, so it cannot be reassigned",
                        self.cx.names.text(name)
                    );
                    self.err(Code::NonReassignableBinding, lhs, &msg);
                } else if flags & local_flags::SHORT != 0 {
                    let msg = format!(
                        "`{}` is bound with `:=`; use `let` to reassign it",
                        self.cx.names.text(name)
                    );
                    self.err(Code::NonReassignableBinding, lhs, &msg);
                    self.reassignable_binding_fix(l);
                } else if flags & local_flags::PARAM != 0
                    && !self.mut_params.iter().any(|(p, _)| *p == l)
                {
                    let text = self.cx.names.text(name).to_owned();
                    let msg = format!("parameter `{text}` cannot be reassigned");
                    self.err(Code::NonReassignableParameterBinding, lhs, &msg);
                    // A parameter is the function's own copy: `mut` is the
                    // one way to reassign it.
                    let syn = self.b.body_mut().local_syn[l.idx()];
                    self.writable_binding_fix(&text, false, true, syn);
                    self.diags.exact_last_fix();
                }
                let refused = self.diags.len() > refused;
                let lt = self.b.local_ty(l);
                let v = match compound {
                    // A refused assignment reports no second error for its
                    // value, as another closure's type would.
                    None if refused => self.stored_expr(rhs, Some(lt), "in this binding")?.0,
                    None => {
                        let (r, t) = self.stored_expr(rhs, Some(lt), "in this binding")?;
                        self.coerce(r, t, lt, rhs, "assignment", ExpectPosition::General)
                    }
                    Some(k) => {
                        let (cur, _) = self.read_local(l, depth, lhs);
                        self.compound(k, cur, lt, rhs, s)?
                    }
                };
                // A refused assignment changes nothing: the closures
                // around it stay `Fn` (`fn.trait.read-only.changes`), so
                // calling one reports nothing more.
                let writes: Vec<_> = self.subs.iter().map(|s| s.writes).collect();
                self.note_write(l, depth);
                if refused {
                    for (s, w) in self.subs.iter_mut().zip(writes) {
                        s.writes = w;
                    }
                }
                self.note_param_write(l, s.index());
                self.set_local(l, v, s.index());
            }
            SyntaxKind::FieldExpr => {
                // `expr.assign.compound.index-place`: a field store whose
                // place indexes checks the place's operands, then its right
                // side, then lowers the place's projections.
                let mark = self.place_operands.len();
                let stored = if Self::indexes(lhs) {
                    match compound {
                        Some(k) => self.compound_operands(lhs, rhs, k),
                        None => self.store_operands(lhs, rhs),
                    }
                } else {
                    Ok(())
                }
                .and_then(|()| self.field_store(lhs, rhs, compound, s));
                self.place_operands.truncate(mark);
                self.compound_operand = None;
                stored?;
            }
            SyntaxKind::IndexExpr => {
                // `expr.assign.compound.index-place`: an element store
                // checks its place's operands, then its right side, then
                // lowers the place's projections.
                let mark = self.place_operands.len();
                let stored = match compound {
                    Some(k) => self.compound_operands(lhs, rhs, k),
                    None => self.store_operands(lhs, rhs),
                }
                .and_then(|()| self.index_store(lhs, rhs, compound, s));
                self.place_operands.truncate(mark);
                self.compound_operand = None;
                stored?;
            }
            SyntaxKind::CallExpr => self.call_place(lhs, rhs, compound, s)?,
            // `grammar.stmt.assign-place`: any other left side is no place.
            _ => self.err(
                Code::InvalidAssignmentTarget,
                lhs,
                "this expression is not a place that can be assigned",
            ),
        }
        Ok(())
    }

    /// `lhs = rhs` or `lhs op= rhs` for the index place `lhs`, `base[key]`.
    fn index_store(
        &mut self,
        lhs: NodeRef<'_>,
        rhs: NodeRef<'_>,
        compound: Option<TokenKind>,
        s: NodeRef<'_>,
    ) -> StageResult<()> {
        let [base, key] = lhs.parts();
        // A place without built-in indexing stores through
        // `IndexSet`'s `&mut self` method, which takes the place's
        // address (`expr.index.trait.mut-ref`). A place reached
        // through a computed reference, `f(h).items`, is one too,
        // as for a `&mut self` method call (`expr.place.receiver`);
        // its root stays parked for the receiver's check.
        if let Some(pt) = self.index_base_place_ty(base)?
            && self.ref_of(pt).is_none()
            && !self.builtin_index_base(pt)
        {
            // A type with no `IndexSet` at all is no place to store
            // into, whatever its binding (`expr.index.trait.write-ref`).
            let set = self.cx.names.known.index_set;
            if compound.is_none() && !self.op_fits(set, pt, None)? {
                self.expr(base, None)?;
                self.no_index_set(pt, lhs);
                return Ok(());
            }
            if let Some(recv) = self.store_receiver(
                base,
                if compound.is_some() {
                    "index_mut"
                } else {
                    "index_set"
                },
            )? {
                self.index_set(recv, (base, key), rhs, compound, (lhs, s))?;
            }
            return Ok(());
        }
        let (br, bt) = self.expr(base, None)?;
        let (br, bt) = self.deref_index_base(br, bt, base.index());
        // `expr.index.trait.store-required`: a string is not a place.
        if self.resolved(bt) == Ty::STRING {
            self.err(
                Code::InvalidAssignmentTarget,
                lhs,
                "this index cannot be assigned",
            );
            return Ok(());
        }
        // No place: a `&mut` reference stores through what it
        // refers to.
        if let Some(recv) = self.stored_through(
            br,
            bt,
            if compound.is_some() {
                "index_mut"
            } else {
                "index_set"
            },
            base,
        ) {
            self.index_set(recv, (base, key), rhs, compound, (lhs, s))?;
        }

        Ok(())
    }

    /// The operands of the compound element store `lhs op= rhs`, checked
    /// once each in source order before any `index_mut` on the place's
    /// path is called (`expr.assign.compound.index-place`, as Rust lowers
    /// a place's operands to temporaries before its projections): the
    /// place's keys and a computed root ([`Self::place_operands`]), then
    /// the right side, against the operator for the element type the
    /// path's types give. When a step's type is not known yet, the right
    /// side is left to [`Self::index_set`], after the place.
    fn compound_operands(
        &mut self,
        lhs: NodeRef<'_>,
        rhs: NodeRef<'_>,
        k: TokenKind,
    ) -> StageResult<()> {
        if let Some(t) = self.place_operands(lhs)? {
            let operand = self.compound_rhs(k, t, rhs)?;
            self.compound_operand = Some((rhs.index(), operand));
        }
        Ok(())
    }

    /// Whether the place `e` reaches its value through an index, whose
    /// projection is a call: then its operands and the value stored are
    /// checked before that call ([`Self::store_operands`]).
    fn indexes(mut e: NodeRef<'_>) -> bool {
        loop {
            match e.kind() {
                SyntaxKind::IndexExpr => return true,
                SyntaxKind::FieldExpr | SyntaxKind::ParenExpr | SyntaxKind::DerefExpr => {
                    let Some(base) = e.children().next() else {
                        return false;
                    };
                    e = base;
                }
                _ => return false,
            }
        }
    }

    /// The field store `lhs = rhs` or `lhs op= rhs`, `lhs` being
    /// `base.name`: through the place `base` names, or a reference to a
    /// struct (`types.value.field-write`, `ref.write.field`).
    fn field_store(
        &mut self,
        lhs: NodeRef<'_>,
        rhs: NodeRef<'_>,
        compound: Option<TokenKind>,
        s: NodeRef<'_>,
    ) -> StageResult<()> {
        let [base] = lhs.parts();
        let fname = self.cx.src.text(self.cx.src.last(lhs)).to_owned();
        // The place the base names, which nothing reads yet
        // (`docs/compiler/tir-v2.md`, "Field writes").
        let Some(op) = self.place_of(base, None, crate::refs::PlaceUse::Write)? else {
            return Ok(());
        };
        let (br, bt) = match op {
            // A struct field changes in a writable place only
            // (`types.value.writable-places`).
            crate::refs::Operand::Place(p) if self.is_value_record_ty(p.ty) => {
                let p = self.promote_place(p, &fname);
                return self.struct_field_assign(p, (base, lhs, rhs, s), &fname, compound);
            }
            crate::refs::Operand::Place(p) => self.read_place(&p, base),
            crate::refs::Operand::Value(r, t) => (r, t),
        };
        // `ref.read.auto`: outer reference levels read through to
        // the last one, which decides the write, as `(*x).f = v`.
        let (mut br, mut bt) = (br, bt);
        while let Some((inner, _)) = self.ref_of(bt)
            && self.ref_of(self.deref_ty(inner)).is_some()
        {
            (br, bt) = self.emit_deref(br, bt, base.index());
        }
        // A field of a referenced value: through `&mut` only
        // (`ref.write.field`).
        let (br, bt) = match self.ref_of(bt) {
            Some((_, false)) => {
                let msg = format!(
                    "this writes through a read-only reference {}; take the reference with `&mut` to write through it",
                    self.show(bt)
                );
                self.err(Code::NotWritable, lhs, &msg);
                return Ok(());
            }
            Some((inner, true)) if self.is_value_record_ty(self.deref_ty(inner)) => {
                let place = crate::refs::Place {
                    root: crate::refs::Root::Deref(br, bt),
                    path: vec![],
                    ty: self.deref_ty(inner),
                };
                let p = self.promote_place(place, &fname);
                return self.struct_field_assign(p, (base, lhs, rhs, s), &fname, compound);
            }
            Some((_, true)) => self.emit_deref(br, bt, base.index()),
            None => (br, bt),
        };
        // A struct value that is no place: its fields cannot change
        // (`types.value.write.other-holder`).
        if self.is_struct_ty(bt) {
            let (_, bt) = self.promote_base(br, bt, &fname, lhs);
            if self.field_of(bt, &fname).is_none() {
                self.unknown_field(bt, &fname, lhs);
                return Ok(());
            }
            self.check_field_visible(bt, &fname, lhs);
            let msg = "this struct value is not a variable or a field of one, so its fields cannot change; copy it into a `let mut` first";
            self.err(Code::NotWritable, lhs, msg);
            return Ok(());
        }
        // A tuple value that is no place, as a struct's.
        if self.is_value_record_ty(bt) {
            if self.tuple_elem_of(bt, &fname).is_none() {
                let msg = format!("no field `{fname}` on {}", self.show(bt));
                self.err(Code::UnknownField, lhs, &msg);
                return Ok(());
            }
            let msg = "this tuple value is not a variable or a field of one, so its elements cannot change; copy it into a `let mut` first";
            self.err(Code::NotWritable, lhs, msg);
            return Ok(());
        }
        // A base whose type an earlier error left unknown adds
        // nothing; the value stored still reports its own errors.
        if matches!(self.resolved(bt), Ty::NEVER | Ty::POISON) {
            self.expr(rhs, Some(Ty::POISON))?;
            return Ok(());
        }
        // No other value has fields to store to, so no promoted
        // ones either. Shared enum data is selected but never
        // stored through (`expr.place.enum-shared-field`).
        if self.is_read_only_member(bt, &fname) {
            let msg = format!("`{fname}` of {} cannot be assigned", self.show(bt));
            self.err(Code::InvalidAssignmentTarget, lhs, &msg);
            return Ok(());
        }
        self.unknown_field(bt, &fname, lhs);
        Ok(())
    }

    /// The operands of the store `lhs = rhs` to an element, or to a field
    /// of one, checked once each in source order before any projection
    /// of the place (`expr.assign.compound.index-place`): the place's
    /// computed root and keys ([`Self::place_operands`]), then the value
    /// stored, against the field's type or the type `IndexSet` stores at
    /// the key. When a step's type, or the
    /// type the impl the key selects stores, is not known yet, the value
    /// is left to [`Self::index_set`], after the place.
    fn store_operands(&mut self, lhs: NodeRef<'_>, rhs: NodeRef<'_>) -> StageResult<()> {
        if lhs.kind() != SyntaxKind::IndexExpr {
            // A field: the value takes the field's type.
            if let Some(t) = self.place_operands(lhs)? {
                let value = self.expr(rhs, Some(t))?;
                self.place_operands.push((rhs.index(), value));
            }
            return Ok(());
        }
        let [base, key] = lhs.parts();
        let Some(bt) = self.place_operands(base)? else {
            return Ok(());
        };
        let bt = self
            .ref_of(bt)
            .map_or(bt, |(inner, _)| self.deref_ty(inner));
        let builtin = self.index_kind(bt);
        let (kr, kt) = self.index_key_value(key, builtin)?;
        self.place_operands.push((key.index(), (kr, kt)));
        // The key's literals settle as [`Self::index_set`] settles them,
        // so the value's type is the one that store gives it.
        let set = self.cx.names.known.index_set;
        self.open_key_choice(set, bt, (kt, key))?;
        self.literal_key_default(set, bt, kt)?;
        let Some(want) = self.index_set_value(bt, kt)? else {
            return Ok(());
        };
        let value = self.expr(rhs, Some(want))?;
        self.place_operands.push((rhs.index(), value));
        Ok(())
    }

    /// Checks the operands of the place `e` in source order, a computed
    /// root and then each key, into [`Ck::place_operands`], and returns
    /// the type of the value the place holds. Each step's type is a lookup:
    /// a field's declared type, or the `Out` of the container's `Index`
    /// at the key, behind any reference. No projection is lowered here.
    /// `None` when a step's type is not known, or the root is no local
    /// or top-level binding and no computed value: the place's own
    /// lowering then reports. Cost: one lookup per step.
    pub(crate) fn place_operands(&mut self, e: NodeRef<'_>) -> StageResult<Option<Ty>> {
        let through = |ck: &Self, t: Ty| ck.ref_of(t).map_or(t, |(inner, _)| ck.deref_ty(inner));
        match e.kind() {
            SyntaxKind::ParenExpr => {
                let [inner] = e.parts();
                self.place_operands(inner)
            }
            SyntaxKind::IndexExpr => {
                let [base, key] = e.parts();
                let Some(bt) = self.place_operands(base)? else {
                    return Ok(None);
                };
                let bt = through(self, bt);
                let builtin = self.index_kind(bt);
                let (kr, kt) = self.index_key_value(key, builtin)?;
                self.place_operands.push((key.index(), (kr, kt)));
                self.index_out(bt, kt)
            }
            SyntaxKind::FieldExpr => {
                let [base] = e.parts();
                let Some(bt) = self.place_operands(base)? else {
                    return Ok(None);
                };
                let bt = through(self, bt);
                let name = self.cx.src.text(self.cx.src.last(e));
                let field = self
                    .field_of(bt, name)
                    .or_else(|| self.tuple_elem_of(bt, name));
                Ok(field.map(|(_, t)| t))
            }
            SyntaxKind::NameExpr | SyntaxKind::BindingPattern => {
                let sym = self.sym_of(e);
                Ok(match self.find_local(sym) {
                    Some((l, _)) if !self.local_generics.contains_key(&l) => {
                        Some(self.b.local_ty(l))
                    }
                    Some(_) => None,
                    None => self.global_binding(sym).map(|g| g.ty),
                })
            }
            SyntaxKind::DerefExpr => {
                let [inner] = e.parts();
                let (r, t) = self.expr(inner, None)?;
                self.place_operands.push((inner.index(), (r, t)));
                Ok(self.ref_of(t).map(|(it, _)| self.deref_ty(it)))
            }
            // `(name := e)` binds its place as it is checked.
            SyntaxKind::BindingExpr => Ok(None),
            _ => {
                let (r, t) = self.expr(e, None)?;
                self.place_operands.push((e.index(), (r, t)));
                Ok(Some(t))
            }
        }
    }

    /// `expr.index.trait.store-required`: a store into a type without `IndexSet`.
    fn no_index_set(&mut self, t: Ty, lhs: NodeRef<'_>) {
        let msg = format!("{} does not implement `IndexSet`", self.show(t));
        self.err(Code::InvalidAssignmentTarget, lhs, &msg);
    }

    /// Whether a value of type `t` indexes as a list, map or string, with
    /// no `IndexSet` call (`expr.index.trait.builtin-direct`).
    fn builtin_index_base(&mut self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, t));
        t == Ty::STRING
            || matches!(
                pool.get(t),
                TyData::Poison | TyData::Never | TyData::Infer(_)
            )
            || self.index_kind(t).is_some()
    }

    /// Whole-element stores keep `IndexSet`, which can insert a missing
    /// key. A compound store instead mutates the `IndexMut` place once.
    fn index_set(
        &mut self,
        (br, bt): (Ref, Ty),
        (_base, key): (NodeRef<'_>, NodeRef<'_>),
        rhs: NodeRef<'_>,
        compound: Option<TokenKind>,
        (lhs, s): (NodeRef<'_>, NodeRef<'_>),
    ) -> StageResult<()> {
        let (kr, kt) = self.expr(key, None)?;
        if let Some(k) = compound {
            // `expr.assign.compound.index-place`: the place's keys, then
            // the right side ([`Self::compound_operands`] checked both
            // when the element type was known), then `index_mut`, so the
            // place's reference lives only for the read and the store.
            let operand = match self.compound_operand.take() {
                Some((at, operand)) if at == rhs.index() => Some(operand),
                _ => match self.index_out(bt, kt)? {
                    Some(t) => Some(self.compound_rhs(k, t, rhs)?),
                    None => None,
                },
            };
            let (reference, rt) = self.index_reference((br, bt), (kr, kt), (key, lhs), true)?;
            if self.ref_of(rt).is_none() {
                return Ok(());
            }
            let (cur, ct) = self.emit_deref(reference, rt, lhs.index());
            let value = match operand {
                Some(operand) => self.compound_apply(operand, (cur, ct), rhs, s)?,
                None => self.compound(k, cur, ct, rhs, s)?,
            };
            self.emit_ref_store(reference, rt, value, s.index());
            return Ok(());
        }
        let set = self.cx.names.known.index_set;
        self.open_key_choice(set, bt, (kt, key))?;
        self.literal_key_default(set, bt, kt)?;
        if !self.op_fits(set, bt, Some(kt))? {
            self.no_index_set(bt, lhs);
            return Ok(());
        }
        if self
            .literal_arg_choice(set, "index_set", (br, bt), (&[key, rhs], kt), s)?
            .is_some()
        {
            return Ok(());
        }
        // The value takes the type the place stores, as a field store
        // takes its field's, so `xs[i] = .None` names its enum.
        let want = self.index_set_value(bt, kt)?;
        let (vr, vt) = self.stored_expr(rhs, want, "through this index")?;
        self.trait_call_args(set, "index_set", br, bt, &[(kr, kt, key), (vr, vt, rhs)], s)?;
        Ok(())
    }

    /// The `Out` of `Index[kt]` for receiver type `bt` (or what it refers
    /// to), the type of the place `index` or `index_mut` lends, when it
    /// normalizes; else none, and the call itself reports.
    fn index_out(&mut self, bt: Ty, kt: Ty) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let index = self.cx.names.known.index;
        let target = self.ref_of(bt).map_or(bt, |(inner, _)| inner);
        let target = self.resolved(self.infer.resolve(pool, target));
        let kt = self.resolved(self.infer.resolve(pool, kt));
        if matches!(pool.get(target), TyData::Infer(_))
            || pool.has_poison(target)
            || pool.has_poison(kt)
            || !self.op_fits(index, bt, Some(kt))?
        {
            return Ok(None);
        }
        let proj = pool.intern_ty(&TyData::Assoc {
            assoc: (self.cx.names).member(index, hd_intern::PathKind::Member, "Out"),
            trait_: index,
            self_ty: target,
            args: pool.list(&[kt]),
        });
        let out = self.normalize_deep(proj)?;
        Ok((!pool.has_assoc(out) && !pool.has_poison(out)).then_some(out))
    }

    /// The value type `V` that `IndexSet[kt, V]` of receiver type `bt`
    /// (or what it refers to) stores, when the impl the key selects fixes
    /// it; else none, and the stored value's own type selects the impl.
    /// Cost: one trait solve, undone.
    fn index_set_value(&mut self, bt: Ty, kt: Ty) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let target = self.ref_of(bt).map_or(bt, |(inner, _)| inner);
        let target = self.resolved(self.infer.resolve(pool, target));
        let kt = self.resolved(self.infer.resolve(pool, kt));
        let snap = self.infer.snapshot();
        let value = self.infer.fresh(pool, VarKind::General);
        let goal = TraitRef {
            trait_: self.cx.names.known.index_set,
            self_ty: target,
            args: pool.list(&[kt, value]),
        };
        let mut found = None;
        if let Answer::Holds { learned, .. } = self.solve(goal)? {
            let _ = self.infer.unify_batch(pool, &learned);
            let t = self.resolved(self.infer.resolve(pool, value));
            // A type with variables the solve made is undone below.
            found = (!pool.has_infer(t)).then_some(t);
        }
        self.infer.rollback(snap);
        Ok(found)
    }

    /// `cur op rhs` for a compound assignment.
    pub(crate) fn compound(
        &mut self,
        k: TokenKind,
        cur: Ref,
        t: Ty,
        rhs: NodeRef<'_>,
        at: NodeRef<'_>,
    ) -> StageResult<Ref> {
        // The right side [`Self::compound_operands`] checked before the
        // place's projections, or else here.
        let operand = match self.compound_operand.take() {
            Some((checked, operand)) if checked == rhs.index() => operand,
            other => {
                self.compound_operand = other;
                self.compound_rhs(k, t, rhs)?
            }
        };
        self.compound_apply(operand, (cur, t), rhs, at)
    }

    /// The right side of `p op= rhs` for a place of type `t`, checked
    /// against the operator's parameter: the operator and the operand.
    fn compound_rhs(
        &mut self,
        k: TokenKind,
        t: Ty,
        rhs: NodeRef<'_>,
    ) -> StageResult<(TokenKind, Ref, Ty)> {
        let op = match k {
            TokenKind::PlusEq => TokenKind::Plus,
            TokenKind::MinusEq => TokenKind::Minus,
            TokenKind::StarEq => TokenKind::Star,
            TokenKind::SlashEq => TokenKind::Slash,
            TokenKind::PercentEq => TokenKind::Percent,
            TokenKind::AmpEq => TokenKind::Amp,
            TokenKind::PipeEq => TokenKind::Pipe,
            TokenKind::CaretEq => TokenKind::Caret,
            TokenKind::ShlEq => TokenKind::Shl,
            // `>>=`, the parser's one other compound operator.
            _ => TokenKind::Shr,
        };
        let param = self.operator_param(op, t)?;
        let want =
            (param.one()).or_else(|| (!matches!(op, TokenKind::Shl | TokenKind::Shr)).then_some(t));
        let (r, rt) = self.expr(rhs, want)?;
        // `expr.assign.compound.ref-read`: a `&T` right side reads its `T`;
        // the place keeps its own type.
        let (r, rt, _) = self.ref_operand(op, (r, rt, false), rhs);
        self.operand_takes(rt, &param);
        Ok((op, r, rt))
    }

    /// `cur op r` for a compound assignment, `(op, r, rt)` from
    /// [`Self::compound_rhs`], converted to the place's type `t`.
    fn compound_apply(
        &mut self,
        (op, r, rt): (TokenKind, Ref, Ty),
        (cur, t): (Ref, Ty),
        rhs: NodeRef<'_>,
        at: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let v = self.binary_values(op, (cur, t), (r, rt), at, rhs)?;
        // `expr.assign.compound.meaning`: the result is stored as
        // `p = p op e` stores it, so an operator whose `Out` is not the
        // place's type is a mismatch there.
        let vt = self.b.ty_of(v);
        Ok(self.coerce(v, vt, t, at, "assignment", ExpectPosition::General))
    }

    /// Resolves every type the body recorded; literal variables with no
    /// other constraint take their default type (`crates/hd_check/DESIGN.md` (type checking) §3.6).
    pub(crate) fn zonk(&mut self, t: Ty) -> Ty {
        let pool = self.pool();
        let r = self.infer.resolve(pool, t);
        if !pool.has_infer(r) {
            return if pool.has_assoc(r) {
                self.normalize_deep(r).unwrap_or(r)
            } else {
                r
            };
        }
        match pool.get(r) {
            TyData::Infer(_) => {
                match self
                    .infer
                    .kind_of(pool, r)
                    .and_then(VarKind::literal_default)
                {
                    Some(d) => {
                        if let Some(k) = self.infer.kind_of(pool, r) {
                            self.note_fallback(r, k);
                        }
                        let _ = self.infer.unify(pool, r, d);
                        d
                    }
                    None => Ty::POISON,
                }
            }
            // A projection whose base is solved now normalizes.
            TyData::Assoc { .. } => {
                let x = pool.map_children(r, &mut Zonk(self));
                self.normalize(x).unwrap_or(x)
            }
            _ => pool.map_children(r, &mut Zonk(self)),
        }
    }

    /// A row with its variables solved; a row variable nothing constrained
    /// is the empty row, the least solution.
    pub(crate) fn zonk_row(&mut self, row: RowId) -> RowId {
        let pool = self.pool();
        let row = self.infer.resolve_row(pool, row);
        let mut d = pool.row_data(row);
        if !d.keys.iter().any(|k| pool.has_infer(*k)) {
            return row;
        }
        let mut keys = Vec::new();
        for k in d.keys {
            if matches!(pool.get(k), TyData::Infer(_)) {
                let empty = pool.intern_ty(&TyData::Row(RowId::EMPTY));
                let _ = self.infer.unify(pool, k, empty);
            } else {
                keys.push(self.zonk(k));
            }
        }
        d.keys = keys;
        pool.row(&d)
    }

    fn zonk_list(&mut self, l: TyList) -> TyList {
        // Owned: `zonk` needs `&mut self` while the items are walked.
        let mut items: Vec<Ty> = self.pool().list_items(l).to_vec();
        for x in &mut items {
            *x = self.zonk(*x);
        }
        self.pool().list(&items)
    }

    /// The interpolated integers whose literal class was open at the
    /// interpolation, once the class is decided: an unsigned class widens
    /// to `u64` and is measured and written by the unsigned helpers
    /// (`expr.interp.display.ref`). A signed class keeps the `i64` forms
    /// it was lowered with. One step per recorded instruction.
    fn settle_open_integer_writes(&mut self) {
        let pool = self.pool();
        let writes = std::mem::take(&mut self.open_integer_writes);
        for (class, r, unsigned) in writes {
            let class = self.zonk(class);
            if !matches!(pool.get(class), TyData::Prim(p) if p.is_unsigned()) {
                continue;
            }
            let i = r.0 as usize;
            let body = self.b.body_mut();
            let Some(def) = unsigned else {
                body.ty[i] = Ty::prim(hd_types::Prim::U64);
                continue;
            };
            let at = body.data[i][0] as usize + 1;
            let words = Callee::Item {
                def,
                targs: hd_types::TyList::EMPTY,
            }
            .words();
            body.extra[at..at + words.len()].copy_from_slice(&words);
        }
    }

    /// The explicit conversion between two different settled types: a
    /// wider function row, else declared variance (Rule TC-6).
    fn conversion_kind(pool: hd_types::Types<'_>, got: Ty, want: Ty) -> Coercion {
        match (pool.get(got), pool.get(want)) {
            (TyData::Fn { .. }, TyData::Fn { .. }) => Coercion::RowSubsume,
            _ => Coercion::Variance,
        }
    }

    /// The conversions accepted while a type in them was open, once the
    /// body settles: one whose types still differ is explicit, as
    /// `coerce` decides for settled types, and one whose types met stays
    /// an identity. One zonk pair and one word write per conversion.
    fn settle_open_coercions(&mut self) {
        let pool = self.pool();
        for (c, got, want) in std::mem::take(&mut self.open_coercions) {
            let (got, want) = (self.zonk(got), self.zonk(want));
            if got == want || pool.has_poison(got) || pool.has_poison(want) {
                continue;
            }
            let kind = Self::conversion_kind(pool, got, want);
            let body = self.b.body_mut();
            let at = body.data[c.0 as usize][1] as usize + 1;
            body.extra[at] = kind as u32;
        }
    }

    pub(crate) fn finish_body(self, root: Ref) -> StageResult<Body> {
        self.finish(root)
    }

    /// A call's choice once inference is done: a `Builtin` choice made
    /// while the self type was still a literal's variable (`Box { value:
    /// 1 } == ...`, `(1, "b") < (2, "a")`, whose tuple template waits
    /// on its elements, or `"${1.5}"`, whose `Display.write` is std's)
    /// becomes the impl the solver finds at the defaulted type. A choice
    /// the solver does not answer with an impl stays.
    fn settle_choice(
        &mut self,
        trait_: DefId,
        self_ty: Ty,
        targs: TyList,
        choice: (hd_tir::ir::ChoiceKind, u32),
    ) -> StageResult<(hd_tir::ir::ChoiceKind, u32)> {
        let pool = self.pool();
        let waited = choice == crate::call::PENDING_CHOICE;
        if !waited
            && (choice.0 != hd_tir::ir::ChoiceKind::Builtin
                || !matches!(pool.get(self_ty), TyData::Adt(..) | TyData::Prim(_)))
        {
            return Ok(choice);
        }
        let n = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let items = pool.list_items(targs);
        let tref = TraitRef {
            trait_,
            self_ty,
            args: pool.list(&items[..n.min(items.len())]),
        };
        // A call whose impl waited takes whatever evidence there is now;
        // with none, an error was reported or a type stayed unknown.
        Ok(match self.solve(tref)? {
            Answer::Holds {
                evidence: ev @ hd_types::solver::Evidence::Impl { .. },
                ..
            } => self.choice_of(Some(&ev)),
            Answer::Holds { evidence: ev, .. } if waited => self.choice_of(Some(&ev)),
            _ if waited => (hd_tir::ir::ChoiceKind::Builtin, 0),
            _ => choice,
        })
    }

    /// Records the body's overflow-checked `usize` operations whose type
    /// came from a literal's default, with the local such an operation
    /// reads (`flow.panic.report.fallback`). `open` is the body's types
    /// before they were resolved, which still name the classes that took
    /// the default.
    fn fallback_rows(&mut self, open: &[Ty]) {
        if self.fell_back.is_empty() {
            return;
        }
        let pool = self.pool();
        let fell: Vec<bool> = open
            .iter()
            .map(|t| {
                self.infer
                    .class_of(pool, *t)
                    .is_some_and(|c| self.fell_back.contains(&c))
            })
            .collect();
        let checked = [
            hd_tir::ir::PrimOp::Add as u32,
            hd_tir::ir::PrimOp::Sub as u32,
            hd_tir::ir::PrimOp::Mul as u32,
            hd_tir::ir::PrimOp::Neg as u32,
            hd_tir::ir::PrimOp::Pow as u32,
        ];
        let usize_ty = Ty::prim(hd_types::Prim::Usize);
        let body = self.b.body_mut();
        let mut rows = Vec::new();
        for (i, tag) in body.tags.iter().enumerate() {
            if *tag != Tag::Prim || !checked.contains(&body.data[i][0]) || body.ty[i] != usize_ty {
                continue;
            }
            // The operands whose type took the default, among the
            // instructions' values.
            let fell_operands: Vec<usize> = body
                .record(body.data[i][1])
                .iter()
                .filter(|r| **r & Ref::CONST_BIT == 0)
                .map(|r| *r as usize)
                .filter(|r| fell[*r])
                .collect();
            if !fell[i] && fell_operands.is_empty() {
                continue;
            }
            let read = fell_operands
                .iter()
                .find_map(|r| body.local_read(*r))
                .map_or(0, |l| l.raw() + 1);
            rows.push([hd_tir::ir::u32_of(i), read]);
        }
        body.fallback = rows;
    }

    fn finish(self, root: Ref) -> StageResult<Body> {
        let ret = *self.rets.base();
        self.finish_with(root, ret, None).map(|(b, ..)| b)
    }

    /// An impl method's inferred result against its impl parameters'
    /// variances (`types.variance.surface`): a method that omits its
    /// result type still counts toward the markers its parameters derive
    /// from the impl target. Declared parameters, results and rows go
    /// through `impl_variance` in lowering; only the inferred result
    /// needs this, once inference has settled it.
    /// `fn.decl.result-required-pub`: a `pub` callable whose body is
    /// checked here writes its result type (`missing-result-type`). Lowering
    /// reports the others, which have no body to infer from. The body was
    /// checked as an omitted result is, so a result it fixes, with no
    /// variable, poison or opaque part, is the fix-it's `-> T`, written
    /// after the parameters (#2751); rustc's E0121 suggests the same.
    fn unstated_result(&mut self, node: NodeRef<'_>, ret: Ty) {
        if !self.cx.src.is_pub(node) || Src::type_child(node).is_some() {
            return;
        }
        let pool = self.pool();
        let known = !(pool.has_poison(ret) || pool.has_infer(ret) || pool.has_opaque(ret));
        let params = Src::child(node, SyntaxKind::ParameterList);
        let span = self.cx.src.span(node);
        let Some((params, true)) = params.map(|p| (p, known)) else {
            let msg = "this declaration must state its result type: write `-> T`";
            self.diags.error(Code::MissingResultType, span, msg);
            return;
        };
        let shown = self.show(ret);
        let msg = format!("this declaration must state its result type: write `-> {shown}`");
        self.diags.error(Code::MissingResultType, span, &msg);
        let at = self.cx.src.span(params);
        let at = hd_base::Span { lo: at.hi, ..at };
        self.diags.add_fix(
            &format!("write `-> {shown}`"),
            hd_diag::FixSafety::Suggestion,
            &[(at, &format!(" -> {shown}"))],
        );
    }

    fn check_inferred_result(&mut self, node: NodeRef<'_>, ret: Ty) {
        // A declared result already checks in lowering, and a poisoned
        // or still-open result already reports elsewhere.
        if Src::type_child(node).is_some() {
            return;
        }
        let pool = self.pool();
        if pool.has_poison(ret) || pool.has_infer(ret) {
            return;
        }
        let item = self.b.body_mut().item;
        let owner = match self.cx.lookup.item(item).map(|i| &i.data) {
            Some(ItemData::Method { owner, .. }) => *owner,
            _ => return,
        };
        let Some(impl_item) = self.cx.lookup.item(owner) else {
            return;
        };
        let hd_resolve::ItemData::Impl { self_ty, .. } = &impl_item.data else {
            return;
        };
        let self_ty = *self_ty;
        let generics = impl_item.generics.clone();
        let Some((target, args)) = pool.adt(self_ty) else {
            return;
        };
        // The built-in collections' variance is the language's, as in
        // lowering.
        let known = self.cx.names.known;
        if target == known.list || target == known.map {
            return;
        }
        let declared = self.declared_variances(target);
        if declared.iter().all(|v| *v == 0) {
            return;
        }
        let global = self.cx.names.pool;
        let var_of = |d: DefId| {
            if d == known.list {
                return vec![1];
            }
            if d == known.map {
                return vec![0, 1];
            }
            self.cx
                .lookup
                .item(d)
                .map_or_default(|i| i.generics.iter().map(|g| g.variance).collect())
        };
        let mut seen = vec![hd_resolve::variance::Seen::default(); generics.len()];
        for (a, v) in global.list_items(args).iter().copied().zip(&declared) {
            hd_resolve::variance::walk(global, a, *v, owner, &var_of, &mut seen);
        }
        let derived: Vec<i8> = seen.iter().map(|s| s.derived()).collect();
        let mut found = vec![hd_resolve::variance::Seen::default(); generics.len()];
        hd_resolve::variance::walk(global, ret, 1, owner, &var_of, &mut found);
        for ((g, marker), seen) in generics.iter().zip(&derived).zip(&found) {
            if seen.breaks(*marker) {
                let msg = format!(
                    "`{}` is declared {}, but it occurs in a {} position here",
                    self.cx.names.text(g.name),
                    if *marker > 0 {
                        "covariant (`+`)"
                    } else {
                        "contravariant (`-`)"
                    },
                    if *marker > 0 {
                        "negative or invariant"
                    } else {
                        "positive or invariant"
                    }
                );
                self.err(Code::InvalidVariance, node, &msg);
                return;
            }
        }
    }

    /// Finishes the body and returns it with `ret` resolved: a function's
    /// result type, inferred when its declaration omits it. Its row facts
    /// are resolved too.
    fn finish_with(
        mut self,
        root: Ref,
        ret: Ty,
        fun: Option<NodeRef<'_>>,
    ) -> StageResult<(Body, Ty, crate::results::RowFacts)> {
        crate::results::finish_local_results(self.cx, self.diags);
        // Queries over completed TIR are not reads by the enclosing body:
        // the instruction's lexical result scope already recorded them.
        let _result_scope = crate::results::finish_scope(self.cx);
        self.finish_bindings()?;
        if self.module_init.is_none() {
            let item = self.b.body_mut().item;
            let facts = std::mem::take(&mut self.facts);
            self.cx.init.borrow_mut().facts.insert(item, facts);
        }
        if !self.crossing_closures.is_empty() {
            let b = self.b.body();
            let topo = hd_tir::ir::Topology::new(b);
            let send = self.cx.names.known.send;
            let roots: Vec<crate::crossing::Root> = (self.crossing_closures.iter())
                .map(|&(i, marker)| crate::crossing::Root {
                    node: b.syn[i as usize],
                    send: marker == send,
                    facts: crate::crossing::root_facts(b, &topo, i as usize),
                })
                .collect();
            self.cx.init.borrow_mut().crossing_roots.extend(roots);
        }
        // A generic parameter's waiting call bound that one implementation alone
        // can satisfy fixes its open classes before they take their defaults
        // (`types.literal.local.obligation.single`).
        for i in 0..self.pending.len() {
            let g = self.pending[i];
            if matches!(g.kind, Waiting::Bound { .. })
                && matches!(g.region_source, Some(RegionSource::Bound(..)))
            {
                self.single_impl_fixes(g.tref);
            }
        }
        self.settle_held_literals()?;
        let pool = self.pool();
        // Literal defaults first, so `x := +0` then `x = y` resolves both.
        let n = self.b.body_mut().ty.len();
        for i in 0..self.b.body_mut().consts.len() {
            let t = self.b.body_mut().consts[i].0;
            let z = self.zonk(t);
            self.b.body_mut().consts[i].0 = z;
        }
        // A tail expression's call parameters are decided here.
        self.close_open_params(0);
        self.close_ref_params(0);
        // A parameter only `never` arguments met is `never`
        // (`types.lct.never.all`); its bounds then fail like any other's.
        for v in std::mem::take(&mut self.never_args) {
            if matches!(pool.get(self.infer.shallow(pool, v)), TyData::Infer(_)) {
                let _ = self.infer.unify(pool, v, Ty::NEVER);
            }
        }
        // Goals that waited for inference, with the defaults in. A bound's
        // evidence is chosen again per instance at collection. What one
        // call goal learns may decide another, so a pass that settled any
        // is followed by another; what still waits then is left to the
        // types that stayed unknown (`cannot-infer-type`). A type only
        // bounds know takes a `@literal_default` first, as nothing else
        // can decide it now.
        self.take_literal_defaults(None);
        let mut defaults = Defaults::Receiver;
        while !self.pending.is_empty() {
            let mut settled = false;
            for g in std::mem::take(&mut self.pending) {
                if self.settle_goal(g, defaults, true)? {
                    settled = true;
                } else {
                    self.pending.push(g);
                }
            }
            if !settled {
                if defaults == Defaults::All {
                    break;
                }
                defaults = Defaults::All;
            }
        }
        for g in std::mem::take(&mut self.pending) {
            if let Waiting::Call { method } = g.kind {
                self.ambiguous_call(g, method)?;
            }
        }
        self.close_call_params(0);
        self.close_assoc_self();
        self.opt_in_obligations()?;
        self.tuple_plan_steps()?;
        self.settle_open_integer_writes();
        self.settle_open_coercions();
        let open = self.b.body_mut().ty.clone();
        // Inferred instances are concrete only after the obligations settle.
        // This memo belongs to this finalization, never a speculative trial.
        let local_impls = self.cx.locals.has_impls();
        // With no local impl, every value sees the module's whole view, so
        // the clean closed types are shared with the run's other bodies.
        let mut cycles = if local_impls {
            crate::value::ProjectionCycles::default()
        } else {
            crate::value::ProjectionCycles::shared(self.cx.global, self.cx.impls.universe)
        };
        let mut cycle_scope = self.impl_stretch;
        let cycle_at = self.at;
        // `types.limit.references`: a value whose type has more origin
        // slots than the limit is an error, and the dependent-result
        // checks, which lay out each slot, skip the body.
        let mut slots = crate::dep_results::SlotCounts::new(self.cx.names.known.suspend);
        // The header check walked the function's written types under the
        // same impls, and reported what they hold.
        if !local_impls {
            for &t in &self.header_tys {
                cycles.checked_elsewhere(t);
            }
        }
        for i in 0..n {
            let syn = self.b.body().syn[i];
            if local_impls && syn != hd_base::NodeIdx::NONE {
                let node = self.cx.src.parse.tree.node(syn);
                self.move_to(self.cx.src.span(node).lo);
                if self.impl_stretch != cycle_scope {
                    cycles = crate::value::ProjectionCycles::default();
                    cycle_scope = self.impl_stretch;
                }
            }
            let t = self.b.body_mut().ty[i];
            let z = self.zonk(t);
            self.b.body_mut().ty[i] = z;
            // §4.15: past `TYPE_DEPTH`, the type walks stop short, so the
            // first value with such a type is an error. The address a call
            // takes of its receiver (`ref_word::LOCAL`) is no type the
            // program writes or infers: it is measured at the place it
            // addresses, whose own value was measured, as rustc's
            // autoref adjustment adds no type to the program. A method
            // call on a value at the limit stays at the limit.
            let measured = match pool.get(z) {
                TyData::Ref { inner, .. }
                    if self.b.body().tags[i] == Tag::Ref
                        && self.b.body().data[i][1] & hd_tir::ir::ref_word::LOCAL != 0 =>
                {
                    inner
                }
                _ => z,
            };
            if pool.depth(measured) > hd_base::limits::TYPE_DEPTH && syn != hd_base::NodeIdx::NONE {
                if !self.diags.has_errors() {
                    let node = self.cx.src.parse.tree.node(syn);
                    self.err(Code::TypeTooLarge, node, TYPE_TOO_LARGE);
                }
                continue;
            }
            if slots.over(pool, z) {
                if !self.too_many_slots && syn != hd_base::NodeIdx::NONE {
                    let node = self.cx.src.parse.tree.node(syn);
                    self.err(Code::TypeTooLarge, node, TOO_MANY_REFERENCES);
                }
                self.too_many_slots = true;
                continue;
            }
            if syn != hd_base::NodeIdx::NONE && !self.diags.has_errors() {
                let node = self.cx.src.parse.tree.node(syn);
                let view = self.cx.impls.hiding(self.unseen());
                match cycles.check_nested(pool, self.cx.lookup, Impls::Owned(&view), self.cx.global, z, &mut self.fuel) {
                    Ok(Some(crate::value::Unsized::Cycle)) => self.err(Code::RecursiveValueType, node,
                        "this instance contains itself by value through an associated payload; use a counted reference (`*`) to break the cycle"),
                    Ok(Some(crate::value::Unsized::TooDeep(head))) => {
                        let message = crate::value::projection_too_deep(&self.show(head));
                        self.depth_err(self.cx.src.span(node), &message);
                    }
                    Err(()) => return out_of_fuel(),
                    Ok(None) => {}
                }
            }
        }
        if local_impls {
            self.move_to(cycle_at);
        }
        for i in 0..self.b.body_mut().local_ty.len() {
            let t = self.b.body_mut().local_ty[i];
            let z = self.zonk(t);
            self.b.body_mut().local_ty[i] = z;
            // A parameter's written type is the header's to report.
            self.too_many_slots |= slots.over(pool, z);
        }
        self.fallback_rows(&open);
        let ret = self.zonk(ret);
        for i in 0..n {
            let tag = self.b.body_mut().tags[i];
            if tag != Tag::Call && tag != Tag::Await {
                continue;
            }
            let rec = self.b.body_mut().data[i][0];
            let at = rec as usize + 1;
            let words = self.b.body_mut().record(rec).to_vec();
            let Some(c) = Callee::from_words(&words) else {
                continue;
            };
            let z = match c {
                Callee::Item { def, targs } => Callee::Item {
                    def,
                    targs: self.zonk_list(targs),
                },
                Callee::TraitMethod {
                    trait_,
                    method,
                    self_ty,
                    targs,
                    choice,
                } => {
                    let self_ty = self.zonk(self_ty);
                    let targs = self.zonk_list(targs);
                    // The impls known at the call (`trait.impl.local.lookup`).
                    let syn = self.b.body_mut().syn[i];
                    if syn != hd_base::NodeIdx::NONE {
                        let node = self.cx.src.parse.tree.node(syn);
                        self.move_to(self.cx.src.span(node).lo);
                    }
                    let choice = self.settle_choice(trait_, self_ty, targs, choice)?;
                    Callee::TraitMethod {
                        trait_,
                        method,
                        self_ty,
                        targs,
                        choice,
                    }
                }
            };
            let nw = z.words();
            self.b.body_mut().extra[at..at + nw.len()].copy_from_slice(&nw);
        }
        // A generic local function's instantiation takes the captures of
        // its defining closure, known once that closure is closed
        // (`sub_flags::GENERIC`).
        {
            let body = self.b.body_mut();
            let mut caps = HashMap::default();
            for i in 0..n {
                if body.tags[i] == Tag::Closure && !body.is_instantiation(i) {
                    let r = body.record(body.data[i][1]);
                    caps.insert(body.data[i][0], (r[0], r[1]));
                }
            }
            for i in 0..n {
                if body.is_instantiation(i)
                    && let Some(&(start, len)) = caps.get(&body.data[i][0])
                {
                    let at = body.data[i][1] as usize;
                    body.extra[at + 1] = start;
                    body.extra[at + 2] = len;
                }
            }
        }
        // Types and type lists kept in records.
        for i in 0..n {
            let tag = self.b.body_mut().tags[i];
            let [a, bw] = self.b.body_mut().data[i];
            let list_at = match tag {
                Tag::ProviderGet => {
                    let at = a as usize + 1;
                    let t = Ty(self.b.body_mut().extra[at]);
                    self.b.body_mut().extra[at] = self.zonk(t).0;
                    continue;
                }
                Tag::With | Tag::ContextNew => {
                    let len = self.b.body_mut().extra[a as usize] as usize;
                    for k in 0..len / 2 {
                        let at = a as usize + 1 + 2 * k;
                        let t = Ty(self.b.body_mut().extra[at]);
                        self.b.body_mut().extra[at] = self.zonk(t).0;
                    }
                    continue;
                }
                Tag::ItemRef => bw as usize + 1,
                Tag::DefaultCall => a as usize + 2,
                Tag::Closure if self.b.body_mut().is_instantiation(i) => bw as usize + 4,
                _ => continue,
            };
            let l = TyList(self.b.body_mut().extra[list_at]);
            self.b.body_mut().extra[list_at] = self.zonk_list(l).0;
        }
        self.finalize_row_adaptations();
        // A global place root's type: an init stores its bindings before
        // their types are settled.
        for at in hd_tir::ir::global_place_types(self.b.body_mut()) {
            let t = Ty(self.b.body_mut().extra[at]);
            self.b.body_mut().extra[at] = self.zonk(t).0;
        }
        if !self.diags.has_errors()
            && !self.cx.results.borrow().has_errors()
            && !self.read_poison_name
        {
            let mut reported = false;
            for (i, &before) in open.iter().enumerate().take(n) {
                let t = self.b.body_mut().ty[i];
                let at = self.b.body_mut().syn[i];
                // Only a variable nothing solved is this body's error. A
                // type that held poison before the unsolved variables
                // were filled came from a declaration that failed to
                // resolve (a callee's signature, a field) and reported it.
                if pool.has_poison(t)
                    && self.b.body_mut().tags[i] != Tag::Poison
                    && at != hd_base::NodeIdx::NONE
                    && !pool.has_poison(self.infer.resolve(pool, before))
                {
                    let node = self.cx.src.parse.tree.node(at);
                    let span = self.cx.src.span(node);
                    if self
                        .absorbed
                        .iter()
                        .any(|a| a.file == span.file && a.lo <= span.lo && span.hi <= a.hi)
                    {
                        continue;
                    }
                    // `expr.collection.empty.error`: wait until inference
                    // finishes (a generic call or default may supply a type),
                    // then report every independent empty literal. Other
                    // unsolved instructions still produce only the first error.
                    // An empty literal's builder start, its one call.
                    let empty_collection = self.b.body().tags[i] == Tag::Call
                        && matches!(node.kind(), SyntaxKind::ListExpr | SyntaxKind::MapExpr)
                        && node.children().next().is_none();
                    if !reported || empty_collection {
                        let tree = &self.cx.src.parse.tree;
                        let parent = tree.parent(at).map(|p| tree.node(p));
                        // A `void` function drops its body's last value.
                        let void_fn = fun
                            .filter(|_| self.infer.resolve(pool, ret) == Ty::VOID)
                            .map(hd_syntax::NodeRef::index);
                        // An empty `{}` whose value is dropped is the empty
                        // block of another language; hd's no-op body is
                        // `pass` (`grammar.suite.nonempty`).
                        let no_op = empty_collection
                            && node.kind() == SyntaxKind::MapExpr
                            && parent.is_some_and(|p| {
                                p.kind() == SyntaxKind::ExprStmt
                                    && value_dropped(tree, p.index(), void_fn)
                            });
                        let msg = match parent {
                            _ if no_op => "`{}` is an empty map, not an empty block; write `pass` for a body that does nothing".to_owned(),
                            Some(op)
                                if Self::left_binary(op.kind())
                                    && op.children().last().map(hd_syntax::NodeRef::index)
                                        == Some(at) =>
                            {
                                let s = self.cx.src.span(node);
                                let text = &self.cx.src.text[s.lo as usize..s.hi as usize];
                                format!(
                                    "annotate this value's type: `{text}` is an operator's right operand, which gets no expected type from it"
                                )
                            }
                            _ => "annotate this value's type".to_owned(),
                        };
                        self.err(Code::CannotInferType, node, &msg);
                        if no_op {
                            let span = self.cx.src.span(node);
                            self.diags.add_fix(
                                "write `pass`",
                                hd_diag::FixSafety::Exact,
                                &[(span, "pass")],
                            );
                        }
                        reported = true;
                    }
                }
            }
        }
        self.check_negated_unsigned();
        self.check_literal_ranges();
        self.check_local_ref_types();
        let mut move_facts = crate::moves::MoveFacts::default();
        if let Some(mut cx) = self.move_base() {
            move_facts = self.check_moves(root, &mut cx)?;
            self.check_moves_out_of_place(&mut cx)?;
            self.check_guard_views(&mut cx);
            self.settle_unbound_disposables(&mut cx);
            self.mark_reads(&mut cx);
        }
        if !self.too_many_slots && !slots.over(pool, ret) {
            self.check_dependent_results(root, ret, fun, &move_facts)?;
        }
        if let Some(node) = fun {
            self.check_inferred_result(node, ret);
            self.unstated_result(node, ret);
        }
        // Capture modes (`crates/hd_tir/DESIGN.md` "Data and closures"): `Copy`
        // for a copyable local when no side assigns it after its declaration
        // or changes its collection in place, `Shared` otherwise. A scoped
        // local-reference capture keeps its loan rather than another owner.
        // `Move` needs the liveness pass and is not chosen yet.
        let modes: Vec<hd_tir::ir::CaptureMode> = {
            let changed = std::mem::take(&mut self.changed_locals);
            // A crossing closure takes each capture as it is: copied, or
            // moved when it is not `Copy` (`fn.crossing.mode.copy`,
            // `fn.crossing.mode.move`).
            let mut crossing = vec![false; self.b.body().cap_local.len()];
            for &(i, _) in &self.crossing_closures {
                let body = self.b.body_mut();
                // `fn.crossing.once`: its body takes its captures.
                let sub = body.data[i as usize][0] as usize;
                body.sub_flags[sub] |= hd_tir::ir::sub_flags::ONCE;
                let body = self.b.body();
                if let [start, len, ..] = *body.record(body.data[i as usize][1]) {
                    for c in start..start.saturating_add(len) {
                        if let Some(x) = crossing.get_mut(c as usize) {
                            *x = true;
                        }
                    }
                }
            }
            let pool = self.pool();
            // A capture shared only because its type may not copy: an
            // instance whose type copies copies it instead
            // (`local_flags::COPY_CAPTURE`).
            let mut copy_captures = Vec::new();
            let modes = (0..self.b.body().cap_local.len())
                .map(|at| {
                    let body = self.b.body();
                    let l = body.cap_local[at];
                    let f = body.local_flags[l.idx()];
                    let ty = self.infer.resolve(pool, body.local_ty[l.idx()]);
                    let owns_noncopyable =
                        !self.copies(ty) && !crate::local_refs::holds_local_ref(pool, ty);
                    if crossing[at] {
                        if self.copies(ty) {
                            hd_tir::ir::CaptureMode::Copy
                        } else {
                            hd_tir::ir::CaptureMode::Move
                        }
                    } else if f & (local_flags::CAPTURED_ASSIGNED | local_flags::MUTATED) != 0
                        || changed.contains(&l)
                    {
                        hd_tir::ir::CaptureMode::Shared
                    } else if owns_noncopyable {
                        copy_captures.push(l);
                        hd_tir::ir::CaptureMode::Shared
                    } else {
                        hd_tir::ir::CaptureMode::Copy
                    }
                })
                .collect();
            // The reasons above are the local's, so every closure that
            // captures it shares it for this one reason alone.
            let body = self.b.body_mut();
            for l in copy_captures {
                body.local_flags[l.idx()] |= local_flags::COPY_CAPTURE;
            }
            modes
        };
        let facts = self.row_facts();
        let waits = self.row_waits();
        if !waits.is_empty() {
            let item = self.b.body_mut().item;
            crate::results::add_waits(self.cx, item, waits);
        }
        // A reported mismatch may leave a value of another type behind
        // (`crates/hd_tir/DESIGN.md` §4.13.11, invariant 4).
        // A poisoned name carries an earlier module diagnostic rather than
        // adding one to this body's buffer, but recovery may leave the same
        // mismatched store as a body-local type error.
        // A comparison's operands, settled with the body.
        if self.cx.source_facts.is_some() {
            let pool = self.pool();
            let primitive = |ck: &mut Self, ty: Ty| match pool.get(ck.zonk(ty)) {
                TyData::Prim(p) => Some(p),
                _ => None,
            };
            for i in 0..self.comparison_tys.len() {
                let (l, r) = self.comparison_tys[i];
                let (left, right) = (primitive(&mut self, l), primitive(&mut self, r));
                if let Some(fact) = self.tool_facts.comparisons.get_mut(i) {
                    fact.left = left;
                    fact.right = right;
                }
            }
            self.tool_facts.settle_discarded_effects(self.b.body());
        }
        self.wire_params_finish();
        let errors = self.diags.has_errors() || self.read_poison_name;
        let tolerated: &[u8] = if errors { &[4] } else { &[] };
        // The backend reads each reference's kind as written (`refs.rs`).
        self.lower_body_refs();
        // Every place starts at its local (`docs/compiler/tir-v2.md`,
        // stage 2 commit 12a). The walkers above read the base reads, so
        // the places are rooted only now. The rebuild renumbers the body,
        // its root block included.
        let body = self.b.body_mut();
        body.sub_root[0] = root.0;
        // M1's cached bodies wait for solved rows in results::take. Other
        // bodies freeze their checked call evidence before verification.
        if !errors && !self.cx.results.borrow().inferring() {
            crate::providers::finalize(self.cx, body)?;
        }
        // The run-time loans, in the body as the checks left it, before
        // the places are rooted (`ref.excl.alias.loan`).
        if let Some((sites, rows, transfers)) = self.run_loans.take()
            && !errors
        {
            hd_tir::own::loans::place(body, &sites, &rows, &transfers)
                .map_err(|e| NotImplemented::bug(Stage::Body, format!("loan placement: {e}")))?;
        }
        // No call is known pure here: the driver roots again across the
        // calls that write nothing, before the ownership passes.
        ROOTS.with(|r| hd_tir::ir::root_places(body, None, &mut r.borrow_mut()));
        let root = Ref(body.sub_root[0]);
        // The read marks hold (invariant 26), where the checker's TIR is
        // verified: each `copy` read's type's answer first, once a type.
        if self.cx.verify_tir && !errors {
            let body = self.b.body();
            let mut copied: Vec<Ty> = (0..body.len())
                .filter(|&i| {
                    body.tags[i] == Tag::Read
                        && body.data[i][1] == hd_tir::ir::ReadMode::Copy as u32
                })
                .map(|i| body.ty[i])
                .collect();
            copied.sort_stable_by_key(|t| t.0);
            copied.dedup();
            let mut q = self.copy_query();
            let answers: HashMap<Ty, bool> = copied
                .into_iter()
                .map(|t| (t, self.copies_in(&mut q, t)))
                .collect();
            let errs = hd_tir::ir::marks::verify_marks(self.b.body(), &mut |t| {
                answers.get(&t).copied().unwrap_or(true)
            });
            if !errs.is_empty() {
                return Err(VerifyError::bug(Stage::Body, "read-mark verifier", &errs));
            }
        }
        let body = self
            .b
            .finish_tolerating(root, &modes, tolerated)
            .map_err(|e| VerifyError::bug(Stage::Body, "TIR verifier", &e))?;
        if let Some(sink) = &self.cx.source_facts
            && (!self.diags.has_errors() || sink.borrow().with_errors)
        {
            sink.borrow_mut().extend(self.tool_facts);
        }
        Ok((body, ret, facts))
    }
}

thread_local! {
    /// The rooting step's tables, reused across the bodies a thread checks.
    static ROOTS: std::cell::RefCell<hd_tir::ir::RootTables> =
        std::cell::RefCell::new(hd_tir::ir::RootTables::default());
}

/// The first number in a literal node's source text, converted straight
/// to `f32` (one rounding, not via `f64`).
fn float_text_f32(text: &str) -> Option<f32> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let number = crate::literals::split_suffix(&text[start..]).0;
    number.replace('_', "").parse::<f32>().ok()
}

/// [`Ck::zonk`] applied to each child of a type, and [`Ck::zonk_row`] to
/// each row.
struct Zonk<'k, 'a, 'c>(&'k mut Ck<'a, 'c>);

/// A resolved type's open literals replaced by their default types, for a
/// message only: it binds nothing. Cost: one walk of the type's
/// variable-holding part.
pub(crate) struct LiteralDefaults<'k, 'a, 'c>(pub(crate) &'k Ck<'a, 'c>);

impl hd_types::TyMap for LiteralDefaults<'_, '_, '_> {
    fn ty(&mut self, t: Ty) -> Ty {
        let pool = self.0.pool();
        if !pool.has_infer(t) {
            return t;
        }
        match pool.get(t) {
            TyData::Infer(_) => self
                .0
                .infer
                .kind_of(pool, t)
                .and_then(VarKind::literal_default)
                .unwrap_or(t),
            _ => pool.map_children(t, self),
        }
    }
    fn row(&mut self, r: RowId) -> RowId {
        r
    }
}

impl hd_types::TyMap for Zonk<'_, '_, '_> {
    fn ty(&mut self, t: Ty) -> Ty {
        self.0.zonk(t)
    }
    fn row(&mut self, r: RowId) -> RowId {
        self.0.zonk_row(r)
    }
}

/// Whether statement `stmt`'s value is dropped: it is not its block's last
/// statement, or the block is a loop's body or the body of `void_fn` (a
/// `void` function), or it ends an `if` or `match` arm whose expression is
/// itself dropped. A block's last statement is otherwise its value (a
/// `let`'s, an argument's, a function's result).
/// Cost: the nesting depth, on an error only.
fn value_dropped(
    tree: &hd_syntax::GreenTree,
    mut stmt: hd_base::NodeIdx,
    void_fn: Option<hd_base::NodeIdx>,
) -> bool {
    let kind = |n: hd_base::NodeIdx| tree.node(n).kind();
    loop {
        let Some(block) = tree.parent(stmt).filter(|&b| kind(b) == SyntaxKind::Block) else {
            return false;
        };
        if tree
            .node(block)
            .children()
            .last()
            .map(hd_syntax::NodeRef::index)
            != Some(stmt)
        {
            return true;
        }
        let Some(mut owner) = tree.parent(block) else {
            return false;
        };
        if Some(owner) == void_fn {
            return true;
        }
        match kind(owner) {
            SyntaxKind::WhileExpr | SyntaxKind::ForExpr => return true,
            SyntaxKind::IfExpr => {}
            SyntaxKind::ElseClause | SyntaxKind::ElseIfClause | SyntaxKind::MatchArm => {
                match tree.parent(owner) {
                    Some(o) if matches!(kind(o), SyntaxKind::IfExpr | SyntaxKind::MatchExpr) => {
                        owner = o;
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
        // The `if` or `match` is dropped when it stands as a statement.
        stmt = match tree.parent(owner) {
            Some(p) if kind(p) == SyntaxKind::ExprStmt => p,
            Some(p) if kind(p) == SyntaxKind::Block => owner,
            _ => return false,
        };
    }
}
