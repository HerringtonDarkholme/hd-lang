//! Module initialization (`crates/hd_tir/DESIGN.md` §4.13.10; spec/lang/
//! 10-modules.md, "Module Initialization"): a module's top-level
//! statements are one `Init` body, checked before its functions so their
//! bodies see the top-level bindings; each body records the init facts
//! (the top-level bindings it reads, the same-module functions it calls);
//! definite initialization combines them bottom-up over the call graph.

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::AdtId;

use hd_base::{DefId, NodeIdx, StageResult, Symbol};
use hd_diag::{Code, DiagBuf};
use hd_resolve::{ImplKind, ItemData, Src};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::Body;
use hd_tir::ir::ReadMode;
use hd_tir::ir::{BodyKind, ChoiceKind, NONE, Place, PlaceRoot, Ref, Tag};
use hd_types::lookup::OWN_TABLE;
use hd_types::solver::{Evidence, PlanStep};
use hd_types::{RowData, RowId, Ty};

use crate::body::{BodyCx, Ck, ExpectPosition, RowFrame, is_out_of_fuel, new_ck, too_complex};

type Set = hd_base::HashSet<hd_base::LocalId>;

/// A top-level `let`'s pattern, annotation, value and `else` clause.
type LetParts<'t> = (
    NodeRef<'t>,
    Option<NodeRef<'t>>,
    NodeRef<'t>,
    Option<NodeRef<'t>>,
);

/// A top-level binding: its item, type and the statement that initializes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Global {
    pub def: DefId,
    pub ty: Ty,
    pub stmt: u32,
    /// The byte where the statement starts: a body written before it
    /// cannot see the binding (`names.exec.not-before`).
    pub at: u32,
    /// Bound with `:=`: not reassignable (expr.bind.one-name).
    pub short: bool,
    /// Bound with `let mut`: a struct value in it changes in place
    /// (`types.value.writable-places`).
    pub mutable: bool,
}

impl Global {
    /// The binding as a REPL input's interface carries it.
    #[must_use]
    pub fn binding(&self) -> InputBinding {
        InputBinding {
            def: self.def,
            ty: self.ty,
            short: self.short,
            mutable: self.mutable,
        }
    }
}

/// A top-level binding as a REPL input's interface carries it for later
/// inputs (`cli.repl.declarations.bindings`): its item, whose path names
/// its storage, its final type, whether it was bound with `:=`, so not
/// reassignable, and whether with `let mut`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputBinding {
    pub def: DefId,
    pub ty: Ty,
    pub short: bool,
    pub mutable: bool,
}

/// The top-level bindings of the module `cx` checked, as its input
/// interface carries them, in statement order.
#[must_use]
pub fn input_bindings(cx: &BodyCx<'_>) -> Vec<InputBinding> {
    let init = cx.init.borrow();
    let mut out: Vec<(u32, InputBinding)> = init
        .globals
        .values()
        .map(|g| (g.stmt, g.binding()))
        .collect();
    out.sort_stable_by_cached_key(|(s, b)| (*s, cx.names.path(b.def)));
    out.into_iter().map(|(_, b)| b).collect()
}

/// The functions and types of a REPL input whose names an earlier input
/// bound as top-level bindings (`cli.repl.redeclare.binding`,
/// `cli.repl.redeclare.type`). The unit interface cannot see those
/// names: the bindings come from the earlier inputs' checks.
pub fn earlier_binding_clashes(
    cx: &BodyCx<'_>,
    heads: &[hd_resolve::Head<'_>],
    diags: &mut DiagBuf,
) {
    let init = cx.init.borrow();
    for h in heads
        .iter()
        .filter(|h| h.kind != hd_resolve::HeadKind::Impl && h.local.is_none() && h.test.is_none())
    {
        let Some(by) = init
            .earlier
            .contains_key(&h.name)
            .then(|| init.declared_by.get(&h.name))
            .flatten()
        else {
            continue;
        };
        let (code, hint) = if h.kind.is_type() || h.kind == hd_resolve::HeadKind::Trait {
            (Code::DuplicateType, "give the new one another name")
        } else {
            (
                Code::DuplicateBinding,
                "give it another name, or bind a `let` and assign it",
            )
        };
        let msg = format!(
            "`{}` is already declared by {by}; {hint}",
            cx.names.text(h.name)
        );
        diags.error(code, hd_resolve::head_name_span(&cx.src, h), &msg);
    }
}

/// What a condition leaves on its two paths: the `:=` bindings that may
/// be uninitialized after it is true, and after it is false
/// (`names.definite.path`, `names.definite.merge`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CondFlow {
    pub node: NodeIdx,
    pub on_true: hd_base::HashSet<hd_base::LocalId>,
    pub on_false: hd_base::HashSet<hd_base::LocalId>,
}

/// What one body or top-level statement reaches directly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InitFacts {
    pub reads: HashSet<DefId>,
    pub calls: HashSet<DefId>,
    /// The dispatch sets it calls through (`module.init.definite.dispatch`),
    /// each named once by its key: a trait's method, for every method of
    /// that name in the module's impls of the trait, or a trait, for
    /// every method of them. The module's summary lists each key's
    /// methods once ([`InitSummary::dispatch`]), so a body's facts do not
    /// grow with the module's impls.
    pub dispatch: HashSet<DefId>,
    /// The top-level bindings it reassigns as a whole (`X = v`,
    /// `X op= v`), the only change a plain `let` binding takes
    /// (`types.bind.let-rebind`). [`summary`] folds them into
    /// [`InitSummary::constants`] and keeps none.
    pub writes: HashSet<DefId>,
}

impl InitFacts {
    /// The nodes these facts call: bodies, then dispatch keys.
    pub fn callees(&self) -> impl Iterator<Item = CallNode> + '_ {
        (self.calls.iter().map(|d| CallNode::Body(*d)))
            .chain(self.dispatch.iter().map(|k| CallNode::Dispatch(*k)))
    }
}

/// A node of a module's init call graph: a body, or a dispatch key
/// ([`InitFacts::dispatch`]), whose callees are the methods it reaches.
/// A trait method is both: its default body, and the key of the impls'
/// same-named methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallNode {
    Body(DefId),
    Dispatch(DefId),
}

/// One top-level statement of a module's init summary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StmtSummary {
    /// The first instruction the statement added to the `Init` body: the
    /// statement's instructions in the root block are those from here to
    /// the next statement's first.
    pub first_inst: u32,
    /// The statement's source bytes.
    pub lo: u32,
    pub hi: u32,
    pub facts: InitFacts,
}

/// A module's init summary (`crates/hd_tir/DESIGN.md` §4.13.10): what
/// `InitOrder` reads of a checked module to order the statements of its
/// module cycle (spec 10 `module.init.cycle.dependency`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InitSummary {
    /// The top-level executable statements, in source order.
    pub stmts: Vec<StmtSummary>,
    /// Each top-level binding and the statement that initializes it; not
    /// a constant-initialized one, which none does (`module.init.constant`).
    pub globals: Vec<(DefId, u32)>,
    /// The top-level bindings only their statement stores: one bound
    /// with `:=` (`expr.bind.one-name`), and one bound with a plain `let`
    /// that no statement or body of the module reassigns
    /// ([`InitFacts::writes`]). Nothing changes either in place
    /// (`ref.place.writable.top-level`), so every read gives the value
    /// its statement stored (`module.init.definite`).
    pub constants: Vec<DefId>,
    /// What each body of the module reaches directly, when anything.
    pub fns: Vec<(DefId, InitFacts)>,
    /// The methods each dispatch key the facts name reaches in this
    /// module ([`InitFacts::dispatch`]).
    pub dispatch: Vec<(DefId, Vec<DefId>)>,
}

/// The init summary of the module `cx` checked: its statements, its
/// bindings, and its bodies' facts. Only the calls `keep` accepts stay: a
/// module cycle never leaves its unit (`module.init.use-graph`), so a
/// call out of it reaches no binding of the cycle. `shared` says a later
/// REPL input may reassign the module's `let` bindings
/// (`cli.repl.declarations.bindings`), so none is constant.
///
/// cost: one pass over the statements' and bodies' facts, and one over
/// the bindings.
#[must_use]
pub fn summary(
    cx: &BodyCx<'_>,
    mut stmts: Vec<StmtSummary>,
    keep: &dyn Fn(DefId) -> bool,
    shared: bool,
) -> InitSummary {
    let init = cx.init.borrow();
    let mut globals: Vec<(DefId, u32)> = (init.globals.values())
        .filter(|g| !init.constant.contains(&g.def))
        .map(|g| (g.def, g.stmt))
        .collect();
    globals.sort_stable_by_cached_key(|(d, s)| (*s, cx.names.path(*d)));
    // Another module never writes a binding (`module.vis.pub.binding.read-only`)
    // and a template body names none (`module.package.template-private.no-binding`),
    // so the module's statements and bodies are every writer.
    let written: HashSet<DefId> = (stmts.iter().map(|s| &s.facts))
        .chain(init.facts.values())
        .flat_map(|f| f.writes.iter().copied())
        .inspect(|_| crate::work::binding_writes(1))
        .collect();
    crate::work::binding_writes(init.globals.len());
    let mut constants: Vec<DefId> = (init.globals.values())
        .filter(|g| !g.mutable && (g.short || (!shared && !written.contains(&g.def))))
        .map(|g| g.def)
        .collect();
    constants.sort_stable_by_cached_key(|d| cx.names.path(*d));
    for s in &mut stmts {
        s.facts.calls.retain(|d| keep(*d));
        s.facts.writes.clear();
    }
    let mut fns: Vec<(DefId, InitFacts)> = init
        .facts
        .iter()
        .map(|(d, f)| {
            let calls = f.calls.iter().copied().filter(|c| keep(*c)).collect();
            (
                *d,
                InitFacts {
                    reads: f.reads.clone(),
                    calls,
                    dispatch: f.dispatch.clone(),
                    writes: HashSet::default(),
                },
            )
        })
        .filter(|(_, f)| !f.reads.is_empty() || !f.calls.is_empty() || !f.dispatch.is_empty())
        .collect();
    fns.sort_stable_by_cached_key(|(d, _)| cx.names.path(*d));
    // Each key once, with its methods: O(keys named + their methods).
    let keys: HashSet<DefId> = (stmts.iter().map(|s| &s.facts))
        .chain(fns.iter().map(|(_, f)| f))
        .flat_map(|f| f.dispatch.iter().copied())
        .collect();
    let mut dispatch: Vec<(DefId, Vec<DefId>)> = init.with_impl_methods(cx, |index| {
        keys.into_iter()
            .map(|k| {
                let reached = index.reached(cx, k);
                (k, reached.iter().copied().filter(|m| keep(*m)).collect())
            })
            .collect()
    });
    dispatch.sort_stable_by_cached_key(|(k, _)| cx.names.path(*k));
    InitSummary {
        stmts,
        globals,
        constants,
        fns,
        dispatch,
    }
}

/// One run of a split `Init` body (spec 10 `module.init.cycle.step`):
/// `body` with only the root-block instructions in `insts`, the
/// instructions of a run of consecutive statements, under the item
/// `item`. The other statements' instructions stay, unreached. The
/// module's constant-initialized bindings go with its first run, so the
/// backend finds each once (`module.init.constant`).
#[must_use]
pub fn init_segment(body: &Body, item: DefId, insts: std::ops::Range<u32>) -> Body {
    let mut b = body.clone();
    b.item = item;
    let root = b.sub_root[0] as usize;
    let at = b.data[root][0] as usize;
    // The driver starts only a module's first run at 0.
    if insts.start != 0 {
        b.const_inits.clear();
        b.const_values.clear();
        b.const_words.clear();
    }
    let kids: Vec<u32> = b
        .record(b.data[root][0])
        .iter()
        .copied()
        .filter(|k| insts.contains(k))
        .collect();
    // The record shrinks in place; the words past its new length are
    // never read.
    b.extra[at] = hd_tir::ir::u32_of(kids.len());
    b.extra[at + 1..at + 1 + kids.len()].copy_from_slice(&kids);
    b
}

/// A module's top-level bindings and the facts its bodies recorded.
#[derive(Default)]
pub struct ModuleInit {
    pub globals: HashMap<Symbol, Global>,
    /// For a REPL input: the top-level bindings of the earlier inputs, by
    /// name, from their input interfaces (`cli.repl.declarations.bindings`).
    /// They ran before this input, so every body and statement sees them,
    /// and no initialization order involves them. The module's own
    /// bindings come first.
    pub earlier: HashMap<Symbol, InputBinding>,
    /// For a REPL input: what declared each name its session holds, by
    /// name (`src/lib.hd` or `repl#N`). A top-level binding of the input
    /// repeats none of them (`cli.repl.redeclare.binding`).
    pub declared_by: HashMap<Symbol, String>,
    pub facts: HashMap<DefId, InitFacts>,
    /// The bindings of the top-level statements the check has not reached
    /// yet: name, definition and source offset. A body checked on demand
    /// for an earlier statement reads them before they have a type
    /// (`names.init.references`).
    pub(crate) pending: HashMap<Symbol, (DefId, u32)>,
    /// The constant-initialized bindings (`module.init.constant`): each
    /// has its value before any statement runs, so no statement of a
    /// module cycle waits for one.
    pub(crate) constant: HashSet<DefId>,
    /// The methods of the module's own trait impls; built on first use
    /// (`module.init.definite.dispatch`).
    impl_methods: Option<ImplMethods>,
    /// The module's top-level bindings by name, which a named constant
    /// reads; built on first use (#1673).
    top_bindings: Option<std::sync::Arc<hd_resolve::TopBindings>>,
    /// The module's crossing closures, for `fn.crossing.global`
    /// ([`crate::crossing::check`]).
    pub(crate) crossing_roots: Vec<crate::crossing::Root>,
}

/// The methods of a module's own trait impls, made in one pass over its
/// items: by trait, and by trait and name, what a call through a bound
/// or a trait value reaches (a dispatch key, [`InitFacts::dispatch`]),
/// and by impl and name, the one method a call with a chosen impl
/// reaches.
#[derive(Clone, Default)]
struct ImplMethods {
    by_trait: HashMap<DefId, Vec<DefId>>,
    same_name: HashMap<(DefId, Symbol), Vec<DefId>>,
    by_impl: HashMap<(DefId, Symbol), DefId>,
}

impl ImplMethods {
    fn of(cx: &BodyCx<'_>) -> Self {
        let mut index = Self::default();
        for it in cx.lookup.own {
            let ItemData::Method { owner, .. } = &it.data else {
                continue;
            };
            if let Some(ItemData::Impl { trait_, .. }) = cx.lookup.item(*owner).map(|i| &i.data)
                && *trait_ != DefId::NONE
            {
                crate::work::scan_work(1);
                index.by_trait.entry(*trait_).or_default().push(it.def);
                (index.same_name.entry((*trait_, it.name)).or_default()).push(it.def);
                index.by_impl.entry((*owner, it.name)).or_insert(it.def);
            }
        }
        index
    }

    /// The methods the dispatch key `key` reaches: a trait method's
    /// same-named methods of the module's impls of its trait, or every
    /// method of the module's impls of a trait. One probe.
    fn reached(&self, cx: &BodyCx<'_>, key: DefId) -> &[DefId] {
        crate::work::scan_work(1);
        let Some(item) = cx.lookup.item(key) else {
            return &[];
        };
        let found = match &item.data {
            ItemData::Method { owner, .. } => self.same_name.get(&(*owner, item.name)),
            _ => self.by_trait.get(&key),
        };
        found.map_or(&[], Vec::as_slice)
    }
}

impl ModuleInit {
    /// Whether top-level binding `def` is bound with `let mut`, of this
    /// module's init or an earlier REPL input: one lookup by its name,
    /// which is the last segment of its path. A binding of another module
    /// is in neither, and only its own module may write it.
    pub(crate) fn global_mutable(&self, names: &hd_resolve::Names<'_>, def: DefId) -> bool {
        let Some(sym) = names.syms.find(names.display_name(def)) else {
            return false;
        };
        crate::work::global_mutability_probe();
        self.globals
            .get(&sym)
            .is_some_and(|g| g.def == def && g.mutable)
            || {
                crate::work::global_mutability_probe();
                self.earlier
                    .get(&sym)
                    .is_some_and(|g| g.def == def && g.mutable)
            }
    }

    /// `f` of the index of the module's impl methods: the one built
    /// already, or one built now (a forked body's index stays with its
    /// fork).
    /// The methods each dispatch key in `keys` reaches, one probe each.
    pub(crate) fn dispatch_reach(
        &self,
        cx: &BodyCx<'_>,
        keys: &HashSet<DefId>,
    ) -> HashMap<DefId, Vec<DefId>> {
        self.with_impl_methods(cx, |index| {
            keys.iter()
                .map(|&k| (k, index.reached(cx, k).to_vec()))
                .collect()
        })
    }

    fn with_impl_methods<R>(&self, cx: &BodyCx<'_>, f: impl FnOnce(&ImplMethods) -> R) -> R {
        match &self.impl_methods {
            Some(index) => f(index),
            None => f(&ImplMethods::of(cx)),
        }
    }

    /// The top-level bindings of the module whose source is `src`.
    pub(crate) fn top_bindings(
        &mut self,
        src: &hd_resolve::Src<'_>,
    ) -> std::sync::Arc<hd_resolve::TopBindings> {
        std::sync::Arc::clone(
            self.top_bindings
                .get_or_insert_with(|| std::sync::Arc::new(hd_resolve::TopBindings::of(src))),
        )
    }

    /// A copy for a forked context ([`crate::fork`]): everything but the
    /// facts, which each body adds on its own.
    pub(crate) fn fork(&self) -> ModuleInit {
        ModuleInit {
            globals: self.globals.clone(),
            earlier: self.earlier.clone(),
            declared_by: self.declared_by.clone(),
            facts: HashMap::default(),
            pending: self.pending.clone(),
            constant: self.constant.clone(),
            impl_methods: self.impl_methods.clone(),
            top_bindings: self.top_bindings.clone(),
            crossing_roots: Vec::new(),
        }
    }

    /// The state of a REPL input before its check: the earlier inputs'
    /// bindings and nothing of its own.
    #[must_use]
    pub fn after(
        earlier: HashMap<Symbol, InputBinding>,
        declared_by: HashMap<Symbol, String>,
    ) -> ModuleInit {
        ModuleInit {
            earlier,
            declared_by,
            ..ModuleInit::default()
        }
    }
}

/// The top-level executable statements of a module, in source order. An
/// enum declaration with shared constructor data counts as one: its
/// constructor expressions run at its source position
/// (`data.shared.module-init.order`).
#[must_use]
pub fn init_statements<'t>(src: &Src<'t>) -> Vec<NodeRef<'t>> {
    src.items()
        .filter(|c| {
            matches!(
                c.kind(),
                SyntaxKind::LetStmt
                    | SyntaxKind::ExprStmt
                    | SyntaxKind::AssignmentStmt
                    | SyntaxKind::DiscardStmt
                    | SyntaxKind::ReturnStmt
                    | SyntaxKind::UsingStmt
                    | SyntaxKind::BreakStmt
                    | SyntaxKind::ContinueStmt
            ) || (c.kind() == SyntaxKind::EnumDecl
                && c.descendants()
                    .any(|d| d.kind() == SyntaxKind::VariantSharedData))
        })
        .collect()
}

/// The statement of a REPL input that is one expression, whose value the
/// REPL shows (`cli.repl.value`): the input's only top-level item, an
/// expression statement that binds nothing. An input of declarations or
/// other statements shows nothing of its own.
fn shown_statement<'t>(cx: &BodyCx<'_>, stmts: &[NodeRef<'t>]) -> Option<NodeRef<'t>> {
    let [s] = stmts else { return None };
    if s.kind() != SyntaxKind::ExprStmt || cx.src.root().children().nth(1).is_some() {
        return None;
    }
    let expr = s.children().next()?;
    // A conditional without a final else is a statement (flow.if.value.else).
    // Leave it on the ordinary void path, including an else-if chain.
    match expr.kind() {
        SyntaxKind::BindingExpr => None,
        SyntaxKind::IfExpr if Src::child(expr, SyntaxKind::ElseClause).is_none() => None,
        _ => Some(*s),
    }
}

/// The global that holds one variant's shared field (`data.shared.not-stored`).
#[must_use]
pub fn shared_global(names: &hd_resolve::Names<'_>, variant: DefId, field: &str) -> DefId {
    names.member(variant, hd_intern::PathKind::Hidden, field)
}

/// Whose top level [`check_init`] checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopLevel {
    /// A module that is not the entry: requirement-free
    /// (`module.init.requirement-free.non-script`).
    Module,
    /// The entry module of a program that has a `main`: requirement-free
    /// (`module.init.requirement-free.non-script`).
    Entry,
    /// A script, the entry module with no `main`: a driver context, as
    /// `main!`'s body is, so it may make bang calls
    /// (`module.init.script-driver`). Its row is inferred under the default
    /// profile (`module.init.script-profile`), and `?` returns from it
    /// (`module.init.script-try.reference-values`).
    Script,
    /// A REPL input: an inferred row too, and a driver context, as
    /// `main!`'s body is, so it may make bang calls. An input that is one
    /// expression shows its value (`cli.repl.value`).
    Input,
}

/// Checks a module's top-level statements as its `Init` body. Returns
/// the body and each statement's summary: its facts and its first
/// instruction. An init that runs out of fuel is one `item-too-complex`
/// on the module, the item it initializes (`too_complex`): its body is
/// poison, with no statement summaries, and every binding whose type is
/// not known yet is poison too, so the module's bodies that read it see
/// no cascade.
pub fn check_init(
    cx: &BodyCx<'_>,
    item: DefId,
    module: &str,
    stmts: &[NodeRef<'_>],
    top: TopLevel,
    diags: &mut DiagBuf,
) -> StageResult<(Body, Vec<StmtSummary>)> {
    match init_steps(cx, item, module, stmts, top, diags) {
        Err(e) if is_out_of_fuel(&e) => {
            poison_bindings(cx, module, stmts);
            let body = too_complex(cx, (item, BodyKind::Init), cx.src.root(), diags)?;
            Ok((body, Vec::new()))
        }
        r => r,
    }
}

/// The top-level bindings of an init that ran out of fuel: a binding
/// with a type the check had not settled, or whose statement it had not
/// reached, is poison.
fn poison_bindings(cx: &BodyCx<'_>, module: &str, stmts: &[NodeRef<'_>]) {
    let mut init = cx.init.borrow_mut();
    for g in init.globals.values_mut() {
        if g.ty.is_local() {
            g.ty = Ty::POISON;
        }
    }
    for (i, s) in (0u32..).zip(stmts.iter()) {
        let mut node = match s.kind() {
            SyntaxKind::LetStmt => Some(*s),
            SyntaxKind::ExprStmt => s
                .children()
                .next()
                .filter(|b| b.kind() == SyntaxKind::BindingExpr),
            _ => None,
        };
        // A chain `a := b := e` binds each name.
        while let Some(n) = node {
            let mut kids = n.undecorated();
            let (pat, rhs) = (kids.next(), kids.last());
            node = rhs.filter(|r| r.kind() == SyntaxKind::BindingExpr);
            for name in pat.map_or_default(|p| pattern_names(cx, p)) {
                let def = cx.names.item(module, cx.names.text(name));
                init.globals.entry(name).or_insert_with(|| Global {
                    def,
                    ty: Ty::POISON,
                    stmt: i,
                    at: cx.src.span(*s).lo,
                    short: s.kind() == SyntaxKind::ExprStmt,
                    mutable: false,
                });
            }
        }
    }
}

/// The names a top-level binding's pattern binds, read from its syntax
/// for the statements the check has not reached: a binding name, a named
/// spread, a data field's shorthand name, and those of every nested
/// pattern. The statement itself binds them through the pattern check.
fn pattern_names(cx: &BodyCx<'_>, pat: NodeRef<'_>) -> Vec<Symbol> {
    let name_of = |n: NodeRef<'_>| {
        n.direct_tokens()
            .find(|t| {
                matches!(
                    cx.src.tkind(*t),
                    Some(TokenKind::Ident | TokenKind::RawIdent)
                )
            })
            .map(|t| cx.src.symbol(t, cx.names.syms))
    };
    let mut out = Vec::new();
    let mut todo = vec![pat];
    while let Some(p) = todo.pop() {
        match p.kind() {
            SyntaxKind::BindingPattern
            | SyntaxKind::SpreadPattern
            | SyntaxKind::DataPatternField
                if p.children().next().is_none() =>
            {
                out.extend(name_of(p));
            }
            SyntaxKind::LiteralPattern | SyntaxKind::RangePattern => {}
            _ => {
                let kids: Vec<NodeRef<'_>> = p.children().collect();
                todo.extend(kids.into_iter().rev());
            }
        }
    }
    out
}

fn init_steps(
    cx: &BodyCx<'_>,
    item: DefId,
    module: &str,
    stmts: &[NodeRef<'_>],
    top: TopLevel,
    diags: &mut DiagBuf,
) -> StageResult<(Body, Vec<StmtSummary>)> {
    let pool = cx.names.pool;
    let row = if matches!(top, TopLevel::Script | TopLevel::Input) {
        // An inferred row: every key is available at the top level.
        pool.row(&RowData {
            keys: vec![],
            params: vec![hd_types::RowParamRef {
                owner: item,
                index: 0,
            }],
        })
    } else {
        RowId::EMPTY
    };
    // A script whose top level uses `?` returns `Result[void, &dyn Error]`,
    // as `main!` with an erased error type does (`module.init.script-try.reference-values`).
    let script_try = top == TopLevel::Script
        && stmts
            .iter()
            .any(|s| s.kind() != SyntaxKind::FnDecl && crate::tests::has_try(*s));
    let ret = if script_try {
        let known = cx.names.known;
        let dyn_error = pool.bare_trait(known.error);
        let dyn_error = pool.reference(dyn_error, false, true);
        pool.intern_ty(&hd_types::TyData::Adt(
            AdtId::Declared(known.result),
            pool.list(&[Ty::VOID, dyn_error]),
        ))
    } else {
        Ty::VOID
    };
    let local = hd_types::LocalPool::new();
    let mut ck = new_ck(cx, &local, item, item, BodyKind::Init, (ret, row), diags);
    ck.module_init = Some(module.to_owned());
    ck.forbidden = (top == TopLevel::Module).then_some("a module's initialization");
    if matches!(top, TopLevel::Script | TopLevel::Input) {
        ck.suspends = vec![true];
    }
    if top == TopLevel::Input {
        ck.shown = shown_statement(cx, stmts).map(|s| (s.index(), None));
    }
    let blk = ck.b.open_block();
    // A body that M1 checks for a statement may read a later binding. An
    // annotated one has its type before its statement runs, so that read
    // is a read before initialization (`module.init.definite`), not an
    // unknown name.
    for (i, s) in (0u32..).zip(stmts.iter()) {
        ck.declare_annotated(i, *s);
        for name in ck.binding_names(*s) {
            ck.later_names.entry(name).or_insert(i);
            let module = ck.module_init.clone().unwrap_or_default();
            let def = cx.names.item(&module, cx.names.text(name));
            let at = cx.src.span(*s).lo;
            cx.init
                .borrow_mut()
                .pending
                .entry(name)
                .or_insert((def, at));
        }
    }
    let mut per_stmt = Vec::new();
    ck.init_vars.1 = top != TopLevel::Input;
    for (i, s) in (0u32..).zip(stmts.iter()) {
        ck.init_stmt = i;
        let start = ck.infer.var_count();
        ck.init_vars.0 = start;
        let first_inst = hd_tir::ir::u32_of(ck.b.body_mut().tags.len());
        ck.top_level(*s).map_err(|e| e.at(cx.src.span(*s)))?;
        // A top-level statement is a body of its own: its open literal
        // classes take their defaults at its end
        // (`types.literal.local.class.open`).
        ck.close_literals(start);
        if let Some((_, Some(shown))) = ck.shown.take() {
            ck.repl_value(shown, *s);
        }
        let span = cx.src.span(*s);
        per_stmt.push(StmtSummary {
            first_inst,
            lo: span.lo,
            hi: span.hi,
            facts: ck.spec.take_facts(),
        });
        // The statement's bindings as another body reads them: a body M1
        // checks for a call further down sees the types decided so far.
        let pool = ck.pool();
        for g in cx.init.borrow_mut().globals.values_mut() {
            if g.stmt != i {
                continue;
            }
            let t = ck.infer.resolve(pool, g.ty);
            if !t.is_local() {
                g.ty = t;
            }
        }
    }
    // Final types of the bindings, before the body's own sweep.
    let mut globals: Vec<(Symbol, Global)> = cx
        .init
        .borrow()
        .globals
        .iter()
        .map(|(k, v)| (*k, *v))
        .collect();
    for (_, g) in &mut globals {
        g.ty = ck.zonk(g.ty);
    }
    cx.init.borrow_mut().globals = globals.into_iter().collect();
    let root = if script_try {
        // The statements ran to the end: `.Ok(void)`.
        let rec = ck.b.refs_record(&[]);
        let unit = ck.b.emit(Tag::NewTuple, NONE, rec, Ty::VOID, NodeIdx::NONE);
        let rec = ck.b.refs_record(&[unit]);
        let ok = ck.b.emit(Tag::NewVariant, 0, rec, ret, NodeIdx::NONE);
        ck.b.close_block(blk, Some(ok), ret, NodeIdx::NONE)
    } else {
        ck.b.close_block(blk, None, Ty::VOID, NodeIdx::NONE)
    };
    let body = ck.finish_body(root)?;
    if matches!(top, TopLevel::Module | TopLevel::Entry) {
        // An empty ambient row does not reject a locally supplied scope.
        // Only the initializer's own operations are constrained here;
        // a closure body keeps its ordinary provider-scope rules
        // (`module.init.requirement-free.operations`).
        let topology = hd_tir::ir::Topology::new(&body);
        for (i, tag) in body.tags.iter().enumerate() {
            if *tag == Tag::With && topology.sub[i] == 0 {
                let node = cx.src.parse.tree.node(body.syn[i]);
                diags.error(
                    Code::MissingRequirement,
                    cx.src.span(node),
                    "requirement-free initialization cannot enter a provider scope",
                );
            }
        }
    }
    Ok((body, per_stmt))
}

/// What a read of a top-level binding by name found
/// ([`Ck::global_read`]).
pub(crate) enum GlobalRead {
    /// No top-level binding this body sees: the name is something else.
    Other,
    /// The read is an error, reported.
    Error,
    /// The binding and its type.
    Binding(DefId, Ty),
}

impl Ck<'_, '_> {
    /// `Store [@def] v`: top-level binding `def`, of type `ty`, takes `v`.
    pub(crate) fn store_global(&mut self, def: DefId, ty: Ty, v: Ref, at: NodeIdx) {
        let word = self.b.place(&Place {
            root: PlaceRoot::Global(def, ty),
            proj: vec![],
        });
        self.b.emit(Tag::Store, word, v.0, Ty::VOID, at);
    }

    /// The bindings that may be uninitialized after `cond` is true and
    /// after it is false; one state for both when `cond` is not a
    /// short-circuit chain.
    pub(crate) fn take_cond_flow(&mut self, cond: NodeRef<'_>) -> (Set, Set) {
        match self.spec.cond_flow_mut().take() {
            Some(f) if f.node == cond.index() => (f.on_true, f.on_false),
            _ => (self.spec.uninit.clone(), self.spec.uninit.clone()),
        }
    }

    /// `l && r` and `l || r`: `r` runs only on the path where `l` is
    /// true (`&&`) or false (`||`), so the bindings `r` declares in the
    /// enclosing scope are skipped on the other path
    /// (`names.definite.skipped`).
    pub(crate) fn short_circuit(
        &mut self,
        n: NodeRef<'_>,
        (l, r): (NodeRef<'_>, NodeRef<'_>),
        and: bool,
        check_rhs: impl FnOnce(&mut Self) -> StageResult<()>,
    ) -> StageResult<()> {
        let (lt, lf) = self.take_cond_flow(l);
        self.spec
            .uninit_mut()
            .replace(if and { lt.clone() } else { lf.clone() });
        let (mark, depth) = (self.spec.bound.len(), self.scopes.len());
        check_rhs(self)?;
        let (rt, rf) = self.take_cond_flow(r);
        let skipped: Set = self.spec.bound[mark..]
            .iter()
            .filter(|(_, d)| d + 1 == depth)
            .map(|(l, _)| *l)
            .collect();
        let union = |sets: [&Set; 3]| sets.into_iter().flatten().copied().collect::<Set>();
        let (on_true, on_false) = if and {
            (rt, union([&lf, &skipped, &rf]))
        } else {
            (union([&lt, &skipped, &rt]), rf)
        };
        self.spec
            .uninit_mut()
            .replace(on_true.union(&on_false).copied().collect());
        self.spec.cond_flow_mut().set(Some(CondFlow {
            node: n.index(),
            on_true,
            on_false,
        }));
        Ok(())
    }

    /// The names a top-level statement binds: those of its pattern.
    fn binding_names(&self, s: NodeRef<'_>) -> Vec<Symbol> {
        let first = s.undecorated().next();
        let pat = match (s.kind(), first) {
            (SyntaxKind::LetStmt, Some(p)) => Some(p),
            (SyntaxKind::ExprStmt, Some(b)) if b.kind() == SyntaxKind::BindingExpr => {
                b.children().next()
            }
            _ => None,
        };
        pat.map_or_default(|p| pattern_names(self.cx, p))
    }

    /// Declares statement `i`'s binding ahead of its statement when it is
    /// a simple `let` with a type annotation that resolves without error;
    /// the statement declares it again when it runs.
    fn declare_annotated(&mut self, i: u32, s: NodeRef<'_>) {
        if s.kind() != SyntaxKind::LetStmt {
            return;
        }
        let (Some(pat), Some(tn)) = (
            s.undecorated().next(),
            s.children().find(|k| k.kind().is_type()),
        ) else {
            return;
        };
        if pat.kind() != SyntaxKind::BindingPattern {
            return;
        }
        let Some(nt) = pat.direct_tokens().find(|t| {
            matches!(
                self.cx.src.tkind(*t),
                Some(TokenKind::Ident | TokenKind::RawIdent)
            )
        }) else {
            return;
        };
        // Its statement resolves the annotation again and reports its
        // errors once.
        let mark = self.diags.mark();
        let ty = self.ty_node(tn);
        let failed = self.diags.errors_since(mark) > 0;
        self.diags.truncate(mark);
        let Ok(ty) = ty else { return };
        if failed || ty.is_local() {
            return;
        }
        let text = self.cx.src.text(nt).to_owned();
        let name = self.cx.names.syms.intern(&text);
        let module = self.module_init.clone().unwrap_or_default();
        let def = self.cx.names.item(&module, &text);
        self.cx.init.borrow_mut().globals.insert(
            name,
            Global {
                def,
                ty,
                stmt: i,
                at: self.cx.src.span(s).lo,
                short: false,
                mutable: pat
                    .direct_tokens()
                    .any(|t| self.cx.src.tkind(t) == Some(TokenKind::KwMut)),
            },
        );
    }

    /// A top-level statement: a simple binding becomes a global.
    fn top_level(&mut self, s: NodeRef<'_>) -> StageResult<()> {
        match s.kind() {
            SyntaxKind::EnumDecl => return self.shared_init(s),
            // `flow.return.outside`, `flow.cleanup.outside`.
            SyntaxKind::ReturnStmt => {
                self.err(
                    Code::ReturnOutsideFunction,
                    s,
                    "`return` needs a function or closure",
                );
                return Ok(());
            }
            SyntaxKind::UsingStmt => {
                self.err(
                    Code::CleanupOutsideScope,
                    s,
                    "a module's top level is not a cleanup scope",
                );
                return Ok(());
            }
            // ruled out: every other syntax kind of a top-level statement has no early answer here;
            // the open set of syntax kinds continues below.
            _ => {}
        }
        self.top_level_binding(s)
    }

    /// A top-level statement: a simple binding becomes a global.
    fn top_level_binding(&mut self, s: NodeRef<'_>) -> StageResult<()> {
        let kids = s.kids();
        let binding = match s.kind() {
            SyntaxKind::LetStmt => {
                let kids: Vec<_> = s.undecorated().collect();
                let pat = kids.first().copied();
                let ty_node = kids.iter().copied().find(|k| k.kind().is_type());
                let rhs = kids
                    .iter()
                    .copied()
                    .skip(1)
                    .find(|k| !k.kind().is_type() && k.kind() != SyntaxKind::ElseClause);
                pat.zip(rhs).map(|(p, r)| (p, ty_node, r, s))
            }
            SyntaxKind::ExprStmt => match kids.first() {
                Some(b) if b.kind() == SyntaxKind::BindingExpr => {
                    let bk = b.kids();
                    match bk.as_slice() {
                        [p, r] => Some((*p, None, *r, *b)),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        let Some((pat, ty_node, rhs, at)) = binding else {
            self.stmt(s, false)?;
            return Ok(());
        };
        let els = kids
            .iter()
            .copied()
            .find(|k| k.kind() == SyntaxKind::ElseClause);
        if pat.kind() == SyntaxKind::BindingPattern
            && pat.children().next().is_none()
            && els.is_none()
        {
            self.top_binding(s, pat, ty_node, rhs, true)?;
            return Ok(());
        }
        self.top_pattern(s, (pat, ty_node, rhs, els), at)
    }

    /// A top-level binding with a pattern, or with an `else`
    /// (`grammar.stmt.let-pattern`): the pattern is checked as a body's
    /// `let` pattern is, evaluating the value once, then each name it
    /// binds becomes a global set at this statement (`names.exec.visible`,
    /// `names.init.required`).
    fn top_pattern(
        &mut self,
        s: NodeRef<'_>,
        (pat, ty_node, rhs, els): LetParts<'_>,
        at: NodeRef<'_>,
    ) -> StageResult<()> {
        // The names are the init body's locals while the pattern is
        // checked, in a scope of their own; the statement hands each to
        // its global, and later statements read the global.
        let users = self.spec.user_locals.len();
        self.scopes.push(HashMap::default());
        let checked = self.let_pattern(pat, ty_node, rhs, els, at);
        let scope = self.scopes.pop().unwrap_or_default();
        self.spec.user_locals_mut().truncate(users);
        checked?;
        let mut bound: Vec<(Symbol, hd_base::LocalId)> = scope.into_iter().collect();
        bound.sort_stable_by_key(|(_, l)| l.idx());
        let module = self.module_init.clone().unwrap_or_default();
        for (name, l) in bound {
            let text = self.cx.names.text(name).to_owned();
            let by = self.cx.init.borrow().declared_by.get(&name).cloned();
            if let Some(by) = by {
                let msg = format!(
                    "`{text}` is already declared by {by}; give it another name, or bind a `let` and assign it"
                );
                self.err(Code::DuplicateBinding, pat, &msg);
            }
            let t = self.b.local_ty(l);
            let v = self.b.get(l, ReadMode::Use, t, at.index());
            let def = self.cx.names.item(&module, &text);
            self.cx.init.borrow_mut().globals.insert(
                name,
                Global {
                    def,
                    ty: t,
                    stmt: self.init_stmt,
                    at: self.cx.src.span(s).lo,
                    short: s.kind() == SyntaxKind::ExprStmt,
                    mutable: self.spec.mut_locals.contains(l),
                },
            );
            if ty_node.is_none() {
                self.spec.global_values_mut().push(v);
            }
            self.store_global(def, t, v, s.index());
        }
        Ok(())
    }

    /// One top-level binding: a global set from its initializer. A chain
    /// declares its inner binding first and returns the global it declared.
    /// `outer`: the statement's own binding, not a chain's inner one, whose
    /// type the outer binding may still settle.
    fn top_binding(
        &mut self,
        s: NodeRef<'_>,
        pat: NodeRef<'_>,
        ty_node: Option<NodeRef<'_>>,
        rhs: NodeRef<'_>,
        outer: bool,
    ) -> StageResult<(DefId, Ty)> {
        // A name pattern: the caller's, or a chain's inner one, which the
        // parser builds as a name (`:=` binds one name).
        let nt = pat.name_part(&self.cx.src.parse.tokens);
        let text = self.cx.src.text(nt).to_owned();
        let name = self.cx.names.syms.intern(&text);
        self.check_prelude_shadow(name, pat);
        let by = self.cx.init.borrow().declared_by.get(&name).cloned();
        if let Some(by) = by {
            let msg = format!(
                "`{text}` is already declared by {by}; give it another name, or bind a `let` and assign it"
            );
            self.err(Code::DuplicateBinding, pat, &msg);
        }
        let chain = (s.kind() == SyntaxKind::ExprStmt && rhs.kind() == SyntaxKind::BindingExpr)
            .then(|| {
                let mut inner = rhs.children();
                inner.next().zip(inner.next())
            })
            .flatten();
        let (annot, statics, payload) = match ty_node {
            Some(n) => {
                let outer = self.annotation_origin.replace((n.index(), s.index()));
                let outer_payload = self.spec.annotation_payload_mut().set(Some(n.index()));
                let checked = self.binding_type(n);
                let payload = self.spec.annotation_payload;
                self.spec.annotation_payload_mut().set(outer_payload);
                self.annotation_origin = outer;
                let (ty, slots) = checked?;
                (Some(ty), slots, payload)
            }
            None => (None, Vec::new(), None),
        };
        if let (Some(t), Some(n)) = (annot, ty_node) {
            self.top_level_annotation(t, n);
        }
        // A constant initializer's instructions are rolled back
        // (`module.init.constant`): the binding has its value before any
        // statement runs, so its statement computes nothing.
        let mark = (
            self.b.checkpoint(),
            self.spec.lit_nodes.len(),
            self.spec.overflow_lits.len(),
            self.spec.neg_nodes.len(),
        );
        // `grammar.stmt.chain`: `a := b := e` binds `b` to `e`, then `a` to
        // the value of that binding, in order.
        let outer_origin = self.initializer_origin.replace((rhs.index(), s.index()));
        let outer_type = self.spec.initializer_type_mut().set(payload);
        let checked_initializer = (|| {
            Ok::<_, hd_base::NotImplemented>(match chain {
                Some((inner_pat, inner_rhs)) => {
                    let (def, ty) = self.top_binding(s, inner_pat, None, inner_rhs, false)?;
                    (self.b.read_global(def, ReadMode::Use, ty, rhs.index()), ty)
                }
                None => self.expr(rhs, annot)?,
            })
        })();
        self.initializer_origin = outer_origin;
        self.spec.initializer_type_mut().set(outer_type);
        let (r, t) = checked_initializer?;
        let (r, t) = match annot {
            Some(a) => (
                self.coerce(r, t, a, rhs, "binding", ExpectPosition::General),
                a,
            ),
            None => (r, t),
        };
        let has_statics = !statics.is_empty();
        if has_statics {
            self.static_values.push((r, statics.into()));
        }
        // `let mut` is judged by `let_mut_binding` (types.value.let-mut).
        let mutable = pat
            .direct_tokens()
            .any(|t| self.cx.src.tkind(t) == Some(TokenKind::KwMut));
        if mutable {
            self.let_mut_binding(t, false, pat);
        }
        let module = self.module_init.clone().unwrap_or_default();
        let def = self.cx.names.item(&module, &text);
        self.cx.init.borrow_mut().globals.insert(
            name,
            Global {
                def,
                ty: t,
                stmt: self.init_stmt,
                at: self.cx.src.span(s).lo,
                short: s.kind() == SyntaxKind::ExprStmt,
                mutable,
            },
        );
        if outer && !has_statics && self.const_init(def, t, rhs) {
            // Every literal of it is in range, as its evaluation found.
            self.b.rollback(mark.0);
            self.spec.lit_nodes_mut().truncate(mark.1);
            self.spec.overflow_lits_mut().truncate(mark.2);
            self.spec.neg_nodes_mut().truncate(mark.3);
        } else {
            if ty_node.is_none() {
                self.spec.global_values_mut().push(r);
            }
            self.store_global(def, t, r, s.index());
        }
        Ok((def, t))
    }

    /// Whether binding `def` of type `t` is constant-initialized
    /// (`module.init.constant`): `rhs` is a constant expression of a
    /// scalar type other than a float or a string, as a const generic
    /// argument is (`types.generic.const.evaluate`), or a constant value
    /// of a type made of several ([`Ck::const_tree`]). The body then gives
    /// the binding that value before any statement runs, and stores none.
    /// An evaluation that fails, as an overflow does, is an error; a
    /// literal out of its type's range already has its own. Only the
    /// statement's own binding asks, so its literals take their types now
    /// as the statement's end would.
    fn const_init(&mut self, def: DefId, t: Ty, rhs: NodeRef<'_>) -> bool {
        if !self.init_vars.1 {
            return false;
        }
        self.close_literals(self.init_vars.0);
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if !matches!(pool.get(t), hd_types::TyData::Prim(_)) {
            let mut words = Vec::new();
            if self.const_tree(rhs, t, &mut words).is_none() {
                return false;
            }
            let b = self.b.body_mut();
            let start = u32::try_from(b.const_words.len()).unwrap_or(u32::MAX);
            let len = u32::try_from(words.len()).unwrap_or(u32::MAX);
            b.const_words.extend(words);
            b.const_values
                .push((def, t, hd_base::Range32::new(start, len)));
            self.cx.init.borrow_mut().constant.insert(def);
            return true;
        }
        let mut words = Vec::new();
        if self.const_tree(rhs, t, &mut words).is_none() {
            return false;
        }
        let [_, lo, hi] = words[..] else {
            return false;
        };
        self.b.body_mut().const_inits.push((def, t, [lo, hi]));
        self.cx.init.borrow_mut().constant.insert(def);
        true
    }

    /// Appends the words of the constant value of `n` of type `t`
    /// (`module.init.constant`, [`hd_tir::ir::const_value`]), or `None`
    /// when `n` is not one: a constant expression of an integer type,
    /// `bool` or `char`; a list literal of such values, or an empty one,
    /// of type `List[T]`, without spreads; a `box` of a constant value of
    /// a shared counted reference type `*T`; or a struct literal of
    /// constant values that names each field, without a spread. Cost: one
    /// visit of each node of `n`.
    fn const_tree(&mut self, n: NodeRef<'_>, t: Ty, out: &mut Vec<u32>) -> Option<()> {
        use hd_tir::ir::const_value::{BOX, FIELDS, LIST, SCALAR};
        use hd_types::TyData;
        let mut n = n;
        while n.kind() == SyntaxKind::ParenExpr {
            n = n.children().next()?;
        }
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        match pool.get(t) {
            TyData::Prim(want) => {
                let bits = self.const_scalar(n, want)?;
                #[expect(clippy::cast_possible_truncation, reason = "the value's two words")]
                out.extend([SCALAR, bits as u32, (bits >> 32) as u32]);
            }
            TyData::Adt(AdtId::Declared(def), args)
                if def == self.cx.names.known.list && n.kind() == SyntaxKind::ListExpr =>
            {
                let elem = self.infer.resolve(pool, *pool.list_items(args).first()?);
                let items: Vec<NodeRef<'_>> = n.children().collect();
                if items.iter().any(|i| i.kind() == SyntaxKind::SpreadExpr) {
                    return None;
                }
                out.extend([LIST, u32::try_from(items.len()).ok()?]);
                if items.is_empty() {
                    return Some(());
                }
                let TyData::Prim(want) = pool.get(elem) else {
                    return None;
                };
                for item in items {
                    let bits = self.const_scalar(item, want)?;
                    #[expect(clippy::cast_possible_truncation, reason = "the value's two words")]
                    out.extend([bits as u32, (bits >> 32) as u32]);
                }
            }
            TyData::Ref {
                inner,
                mutable: false,
                counted: true,
            } if n.kind() == SyntaxKind::CallExpr => {
                let [callee, args] = n.parts();
                let name = match callee.kind() {
                    SyntaxKind::TypeArgsExpr => callee.children().next()?,
                    _ => callee,
                };
                let core = DefId::from_raw(self.cx.names.known.core_module.raw());
                let boxed = self.cx.names.member(core, hd_intern::PathKind::Item, "box");
                if name.kind() != SyntaxKind::NameExpr
                    || self.cx.src.text(self.cx.src.first(name)) != "box"
                    || !self.standard_name("box", boxed, self.cx.src.span(name).lo)
                {
                    return None;
                }
                let [arg] = args.children().collect::<Vec<_>>()[..] else {
                    return None;
                };
                if arg.kind() != SyntaxKind::Argument {
                    return None;
                }
                out.push(BOX);
                self.const_tree(arg.children().next()?, inner, out)?;
            }
            TyData::Adt(AdtId::Declared(def), args) if n.kind() == SyntaxKind::DataExpr => {
                let Some(ItemData::Struct(fields, _)) =
                    self.cx.lookup.item(def).map(|i| i.data.clone())
                else {
                    return None;
                };
                let inits: Vec<NodeRef<'_>> = n.children().skip(1).collect();
                if inits.len() != fields.len()
                    || inits.iter().any(|f| f.kind() != SyntaxKind::DataFieldInit)
                {
                    return None;
                }
                let targs = pool.list_items(args).to_vec();
                out.extend([FIELDS, u32::try_from(fields.len()).ok()?]);
                for f in &fields {
                    let init = inits.iter().find(|i| self.sym_of(**i) == f.name)?;
                    let value = init.children().next()?;
                    let ft = pool.subst_owner(f.ty, def, &targs);
                    self.const_tree(value, ft, out)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// The bits of constant expression `n` of scalar type `want`, as
    /// [`Ck::const_tree`] takes them: `None` for a float, a string or an
    /// expression that is not constant. A failed evaluation is an error.
    fn const_scalar(&mut self, n: NodeRef<'_>, want: hd_types::Prim) -> Option<u64> {
        use hd_resolve::const_eval::{ConstName, const_initializer};
        if want.is_float() || want == hd_types::Prim::String {
            return None;
        }
        let src = self.cx.src;
        let tops = self.cx.init.borrow_mut().top_bindings(&src);
        let mut lookup = |name: &str, _: bool| tops.get(&src, name).unwrap_or(ConstName::Runtime);
        match const_initializer(&src, n, want, &mut lookup) {
            Ok(Some(v)) => Some(v.bits()),
            Ok(None) => None,
            Err(e) => {
                let mut at = n;
                while let (SyntaxKind::ParenExpr | SyntaxKind::UnaryExpr, Some(k)) =
                    (at.kind(), at.children().next())
                {
                    at = k;
                }
                if at.kind() != SyntaxKind::LiteralExpr {
                    self.err(e.code, n, &e.message);
                }
                None
            }
        }
    }

    /// An enum's shared constructor data (`data.shared.module-init`): each
    /// variant's constructor call, checked against the shared parameters,
    /// sets one global per shared field. Omitted defaults are `DefaultCall`s
    /// over the earlier values (`data.shared.default.eval-order`).
    fn shared_init(&mut self, s: NodeRef<'_>) -> StageResult<()> {
        let tokens = &self.cx.src.parse.tokens;
        let t = s.name_part(tokens);
        let ename = self.cx.src.text(t).to_owned();
        let module = self.module_init.clone().unwrap_or_default();
        let def = self.cx.names.item(&module, &ename);
        // `top_level` selects an EnumDecl; header lowering registers its
        // enum before any initializer runs. A failed header has already
        // reported the missing or conflicting declaration.
        let Some(ItemData::Enum {
            shared, variants, ..
        }) = self.cx.lookup.item(def).map(|item| &item.data)
        else {
            return Ok(());
        };
        let params: Vec<(Symbol, Ty)> = shared.iter().map(|f| (f.name, f.ty)).collect();
        // The enum's variants by name, the first of a repeated name
        // winning, built once: one lookup per syntax variant, not a scan.
        let mut by_name: hd_base::HashMap<&str, &hd_resolve::iface::Variant> =
            hd_base::HashMap::default();
        for x in variants {
            crate::work::shared_variant_probe();
            by_name.entry(self.cx.names.text(x.name)).or_insert(x);
        }
        for v in s
            .descendants()
            .filter(|c| c.kind() == SyntaxKind::EnumVariant)
        {
            let Some(vt) = v.name(&self.cx.src.parse.tokens) else {
                continue;
            };
            let vname = self.cx.src.text(vt).to_owned();
            crate::work::shared_variant_probe();
            let Some(var) = by_name.get(vname.as_str()).copied() else {
                continue;
            };
            let Some(sd) = v
                .children()
                .find(|c| c.kind() == SyntaxKind::VariantSharedData)
            else {
                let msg = format!("variant `{vname}` gives no shared data of `{ename}`");
                self.err(Code::MissingRequiredField, v, &msg);
                continue;
            };
            let owner = self.cx.src.text(self.cx.src.first(sd)).to_owned();
            if owner != ename {
                let msg = format!("`{owner}` is not the enclosing enum `{ename}`");
                self.err(Code::VariantResultOwner, sd, &msg);
                continue;
            }
            let al = sd.children().find(|c| c.kind() == SyntaxKind::ArgumentList);
            let args = self.args_of(al);
            let vals = self.shared_args(s, &params, &args, sd, &ename)?;
            for (f, r) in shared.iter().zip(vals) {
                let fname = self.cx.names.text(f.name).to_owned();
                let g = shared_global(&self.cx.names, var.def, &fname);
                self.store_global(g, f.ty, r, sd.index());
            }
        }
        Ok(())
    }

    /// One variant's constructor arguments against the shared parameters:
    /// explicit arguments first, then each omitted default in parameter
    /// order, inline, with the earlier parameters in scope
    /// (`data.shared.default.eval-order`, `data.shared.default.scope`).
    fn shared_args(
        &mut self,
        decl: NodeRef<'_>,
        params: &[(Symbol, Ty)],
        args: &crate::call::Args<'_>,
        at: NodeRef<'_>,
        ename: &str,
    ) -> StageResult<Vec<Ref>> {
        let mut slots: Vec<Option<Ref>> = vec![None; params.len()];
        if args.positional.len() > params.len() {
            let msg = crate::call::takes_arguments(ename, params.len());
            self.err(Code::ArgumentCount, at, &msg);
        }
        for (i, e) in args.positional.iter().enumerate() {
            let w = params.get(i).map(|p| p.1);
            let (r, t) = self.expr(*e, w)?;
            if let (Some(w), Some(s)) = (w, slots.get_mut(i)) {
                *s = Some(self.coerce(r, t, w, *e, "argument", ExpectPosition::General));
            }
        }
        // `expr.call.spread.inputs`: a tuple fills the remaining parameters,
        // one element each (`data.shared.arguments`).
        if let Some(sp) = args.spread {
            if let Some(late) = args.after_spread.first() {
                let msg = "a positional spread must be the final positional argument";
                self.err(Code::NonfinalPositionalSpread, *late, msg);
            }
            let from = args.positional.len().min(params.len());
            let tys: Vec<Ty> = params[from..].iter().map(|p| p.1).collect();
            let pool = self.pool();
            let want = pool.product(pool.list(&tys), None);
            let (r, t) = self.expr(sp, Some(want))?;
            let r = self.coerce(r, t, want, sp, "argument", ExpectPosition::General);
            for (k, &ty) in (0u32..).zip(&tys) {
                slots[from + k as usize] = Some(self.b.field(r, k, ReadMode::Use, ty, sp.index()));
            }
        }
        for (pname, e) in &args.named {
            let Some(i) = params
                .iter()
                .position(|p| self.cx.names.text(p.0) == pname.as_str())
            else {
                let msg = format!("`{ename}` has no parameter `{pname}`");
                self.err(Code::UnknownNamedArgument, *e, &msg);
                continue;
            };
            if slots[i].is_some() {
                let msg = format!("`{pname}` is given twice");
                self.err(Code::DuplicateArgument, *e, &msg);
                continue;
            }
            let (r, t) = self.expr(*e, Some(params[i].1))?;
            slots[i] =
                Some(self.coerce(r, t, params[i].1, *e, "argument", ExpectPosition::General));
        }
        let defaults: Vec<Option<NodeRef<'_>>> = decl
            .children()
            .find(|c| c.kind() == SyntaxKind::ParameterList)
            .map_or_default(|pl| {
                pl.children()
                    .map(|p| {
                        p.children()
                            .find(|c| c.kind() == SyntaxKind::DefaultValue)
                            .and_then(|dv| dv.children().next())
                    })
                    .collect()
            });
        let mut out = Vec::new();
        for (i, s) in slots.into_iter().enumerate() {
            if let Some(r) = s {
                out.push(r);
                continue;
            }
            let Some(e) = defaults.get(i).copied().flatten() else {
                let msg = format!("`{ename}` needs `{}`", self.cx.names.text(params[i].0));
                self.err(Code::MissingRequiredField, at, &msg);
                return Ok(Vec::new());
            };
            self.scopes.push(HashMap::default());
            for (k, r) in out.iter().enumerate() {
                // A shared constructor parameter is a field, not a local.
                self.check_local_name(params[k].0, e);
                let l = self.b.local(
                    params[k].1,
                    params[k].0,
                    hd_tir::ir::local_flags::ASSIGNED,
                    e.index(),
                );
                self.scopes.top_mut().insert(params[k].0, l);
                self.set_local(l, *r, e.index());
            }
            // A shared default is requirement-free
            // (`data.shared.default.empty-row`).
            self.rows.push(RowFrame::Declared(RowId::EMPTY));
            let saved = self.default_row.replace(false);
            let checked = self.expr(e, Some(params[i].1));
            self.default_row = saved;
            self.rows.pop();
            let (r, t) = checked?;
            self.scopes.pop();
            out.push(self.coerce(r, t, params[i].1, e, "default", ExpectPosition::General));
        }
        Ok(out)
    }

    /// The shared parameter of an enum type that `name` selects: its
    /// stored name and type. An unnamed parameter is selected as `_N` and
    /// is stored under its position `N` (`data.shared.parameters`).
    pub(crate) fn shared_param(&self, t: Ty, name: &str) -> Option<(Symbol, Ty)> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        let hd_types::TyData::Adt(AdtId::Declared(def), _) = pool.get(t) else {
            return None;
        };
        let ItemData::Enum { shared, .. } = &self.cx.lookup.item(def)?.data else {
            return None;
        };
        let sym = self.cx.names.syms.intern(name);
        let position = name
            .strip_prefix('_')
            .filter(|d| d.parse::<usize>().is_ok())
            .map(|d| self.cx.names.syms.intern(d));
        shared
            .iter()
            .find(|f| f.name == sym)
            .or_else(|| shared.iter().find(|f| Some(f.name) == position))
            .map(|f| (f.name, f.ty))
    }

    /// A shared field read on an enum value (`data.shared.per-variant`):
    /// the global of the value's variant, chosen by a `SwitchTag` chain.
    pub(crate) fn shared_field(
        &mut self,
        r: Ref,
        t: Ty,
        name: &str,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        self.shared_field_as(r, t, name, false, n)
    }

    /// A shared reference to the shared field `name` of the enum value
    /// `r` (`expr.place.enum-shared-field`): the address of its variant's
    /// global, chosen by a `SwitchTag` chain, and the field's type. The
    /// field is a read-only place, so `&` and a `&self` receiver borrow
    /// the variant's data instead of copying it.
    pub(crate) fn shared_field_ref(
        &mut self,
        r: Ref,
        t: Ty,
        name: &str,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let (v, ft) = self.shared_field_as(r, t, name, true, n)?;
        Some((v, self.ref_ty(ft, false, false)))
    }

    /// [`Self::shared_field`], or with `by_ref` [`Self::shared_field_ref`].
    fn shared_field_as(
        &mut self,
        r: Ref,
        t: Ty,
        name: &str,
        by_ref: bool,
        n: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let (field, ft) = self.shared_param(t, name)?;
        let pool = self.pool();
        let hd_types::TyData::Adt(AdtId::Declared(def), _) = pool.get(t) else {
            return None;
        };
        let item = self.cx.lookup.item(def)?;
        let ItemData::Enum { variants, .. } = &item.data else {
            return None;
        };
        let name = self.cx.names.text(field).to_owned();
        let name = name.as_str();
        let globals: Vec<DefId> = variants
            .iter()
            .map(|v| shared_global(&self.cx.names, v.def, name))
            .collect();
        if globals.is_empty() {
            return None;
        }
        Some((self.shared_chain(r, &globals, 0, (ft, by_ref), n), ft))
    }

    /// The value, or with `by_ref` the address, of global `globals[k]`
    /// or a later one, chosen by the tag of `r`.
    fn shared_chain(
        &mut self,
        r: Ref,
        globals: &[DefId],
        k: usize,
        (ft, by_ref): (Ty, bool),
        n: NodeRef<'_>,
    ) -> Ref {
        let rt = if by_ref {
            self.ref_ty(ft, false, false)
        } else {
            ft
        };
        let get = |ck: &mut Self, g: DefId| {
            if by_ref {
                let word = ck.b.place(&hd_tir::ir::Place {
                    root: hd_tir::ir::PlaceRoot::Global(g, ft),
                    proj: vec![],
                });
                ck.b.emit(Tag::Ref, word, 0, rt, n.index())
            } else {
                ck.b.read_global(g, ReadMode::Use, ft, n.index())
            }
        };
        if k + 1 >= globals.len() {
            return get(self, globals[k]);
        }
        let then_b = self.b.open_block();
        let v = get(self, globals[k]);
        let then = self.b.close_block(then_b, Some(v), rt, n.index());
        let else_b = self.b.open_block();
        let w = self.shared_chain(r, globals, k + 1, (ft, by_ref), n);
        let other = self.b.close_block(else_b, Some(w), rt, n.index());
        let rec = self
            .b
            .refs_record(&[Ref(u32::try_from(k).unwrap_or(0)), then, other]);
        self.b.emit(Tag::SwitchTag, r.0, rec, rt, n.index())
    }

    /// A top-level binding read from any body of the module.
    pub(crate) fn global_get(&mut self, name: Symbol, n: NodeRef<'_>) -> Option<(Ref, Ty)> {
        match self.global_read(name, n) {
            GlobalRead::Other => None,
            GlobalRead::Error => Some(self.poison_value(n)),
            GlobalRead::Binding(def, ty) => {
                self.note_use(def, &[], n);
                Some((self.b.read_global(def, ReadMode::Use, ty, n.index()), ty))
            }
        }
    }

    /// The checks and facts of a read of the top-level binding `name`,
    /// without its value: [`Self::global_get`]'s, and a reference's to
    /// a place the binding starts (`refs.rs`, `make_ref`).
    pub(crate) fn global_read(&mut self, name: Symbol, n: NodeRef<'_>) -> GlobalRead {
        let (own, earlier) = {
            let init = self.cx.init.borrow();
            (
                init.globals.get(&name).copied(),
                init.earlier.get(&name).copied(),
            )
        };
        // A statement, or a closure it creates, that names a binding a
        // later statement declares reads it before its initialization
        // (`module.init.definite`); the binding has no type yet.
        if self.module_init.is_some()
            && own.is_none_or(|g| g.stmt > self.init_stmt)
            && self
                .later_names
                .get(&name)
                .is_some_and(|s| *s > self.init_stmt)
        {
            let msg = format!(
                "`{}` is bound by a later statement, so this statement reads it before its initialization",
                self.cx.names.text(name)
            );
            self.err(Code::TopLevelReadBeforeInitialization, n, &msg);
            return GlobalRead::Error;
        }
        // A body checked on demand for an earlier statement names a binding
        // no statement has declared yet. Its read is a fact of the body,
        // which the initialization check weighs against the statement that
        // reaches the body (`names.init.references`); the binding has no
        // type yet.
        if own.is_none() && earlier.is_none() && self.module_init.is_none() {
            let pending = self.cx.init.borrow().pending.get(&name).copied();
            if let Some((def, at)) = pending {
                if self.at < at {
                    let msg = format!(
                        "`{}` is bound further down the module, so it is not visible here",
                        self.cx.names.text(name)
                    );
                    self.err(Code::BindingNotYetVisible, n, &msg);
                } else {
                    self.fact_read(def);
                    self.cx.results.borrow_mut().note_poisoned_read();
                }
                return GlobalRead::Error;
            }
        }
        let imported = (own.is_none() && earlier.is_none())
            .then(|| self.imported_binding(name))
            .flatten();
        if own.is_none() && earlier.is_none() && imported.is_none() {
            return GlobalRead::Other;
        }
        // A template body names no top-level binding
        // (`module.package.template-private.no-binding`).
        if self.in_template.is_some() {
            let msg = format!(
                "a template body cannot name the top-level binding `{}`",
                self.cx.names.text(name)
            );
            self.err(Code::TemplateNamesBinding, n, &msg);
            return GlobalRead::Error;
        }
        let Some(g) = own else {
            // Another module's public binding, of its written type
            // (`module.vis.pub.binding.uses`). Its module's statement
            // initializes it: the read joins the cycle's read set
            // (`module.init.cycle.dependency`).
            if let Some((def, ty)) = imported {
                self.fact_read(def);
                return GlobalRead::Binding(def, ty);
            }
            // An earlier REPL input's binding (`cli.repl.declarations.bindings`)
            // is initialized already: any statement or body sees it, and
            // reading it orders nothing in this module's initialization.
            return match earlier {
                Some(g) => GlobalRead::Binding(g.def, g.ty),
                None => GlobalRead::Other,
            };
        };
        // Inside the init body, a binding is visible from its statement on.
        if self.module_init.is_some() && g.stmt >= self.init_stmt {
            return GlobalRead::Other;
        }
        // `names.exec.not-before`: a function declared before the binding
        // does not see it, though it runs later.
        if self.module_init.is_none() && self.at < g.at {
            let msg = format!(
                "`{}` is bound further down the module, so it is not visible here",
                self.cx.names.text(name)
            );
            self.err(Code::BindingNotYetVisible, n, &msg);
            return GlobalRead::Error;
        }
        // Read by a body M1 checks while the top level is being checked,
        // a binding whose type is still open holds the init body's
        // variables: it has no type yet.
        if self.module_init.is_none() && g.ty.is_local() {
            let msg = format!(
                "the type of `{}` is not decided before this function's result is inferred; annotate the binding",
                self.cx.names.text(name)
            );
            self.err(Code::CannotInferType, n, &msg);
            return GlobalRead::Error;
        }
        self.fact_read(g.def);
        // A binding whose initializer or pattern reported an error has a
        // poison type; reading it reports nothing further, as reading a
        // poisoned local does.
        if self.pool().has_poison(g.ty) {
            self.spec.read_poison_name_mut().set(true);
        }
        GlobalRead::Binding(g.def, g.ty)
    }

    /// The public binding of another module that `name` names here, by
    /// `use` or `pub use` (`module.vis.pub.binding.uses`): its item and
    /// the type its header writes. A local declaration of that name hides
    /// it; the module's own binding is `ModuleInit::globals`'. One probe
    /// of the scope and one of the items.
    pub(crate) fn imported_binding(&self, name: Symbol) -> Option<(DefId, Ty)> {
        if self.cx.locals.at(name, self.at).is_some() {
            return None;
        }
        let scope = self.cx.scope_at(self.at);
        let row = *scope.index.get(&name)? as usize;
        let b = scope.binding[row];
        if b.kind != hd_resolve::BindingKind::Item || scope.origin[row] == hd_resolve::Origin::Own {
            return None;
        }
        let def = DefId::from_raw(b.value);
        match self.cx.lookup.item(def)?.data {
            ItemData::Binding(ty) => Some((def, ty)),
            _ => None,
        }
    }

    /// The public binding `def` of type `ty`, which a module path names
    /// (`codes.EXIT_OK`, `module.vis.pub.binding.uses`): another module's
    /// reads its global, as an imported name does. The module's own
    /// binding reaches here only where its name is not visible, such as
    /// its own initializer, which names an unknown binding.
    pub(crate) fn binding_by_path(
        &mut self,
        def: DefId,
        ty: Ty,
        name: &str,
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        let sym = self.cx.names.syms.intern(name);
        let scope = self.cx.scope_at(self.at);
        let own = scope.index.get(&sym).is_some_and(|&row| {
            scope.origin[row as usize] == hd_resolve::Origin::Own
                && scope.binding[row as usize].value == def.raw()
        });
        if own {
            self.unknown_name(name, n, crate::call::NameUse::Value);
            return (Ref(NONE), Ty::POISON);
        }
        self.fact_read(def);
        (self.b.read_global(def, ReadMode::Use, ty, n.index()), ty)
    }

    /// Reports a write to `name` when it is another module's public
    /// binding, which only its module writes
    /// (`module.vis.pub.binding.read-only`); whether it is one.
    pub(crate) fn imported_write(&mut self, name: Symbol, at: NodeRef<'_>) -> bool {
        let own = {
            let init = self.cx.init.borrow();
            init.globals.contains_key(&name) || init.earlier.contains_key(&name)
        };
        let Some((def, _)) = (!own).then(|| self.imported_binding(name)).flatten() else {
            return false;
        };
        let msg = format!(
            "`{}` is a public binding of `{}`, which only its module writes; call a function of that module that changes it",
            self.cx.names.text(name),
            self.cx.names.module_of(def)
        );
        self.err(Code::NotWritable, at, &msg);
        true
    }

    /// Records a call or reference of a same-module function. A call of a
    /// trait method reaches every implementation of it in the module
    /// (`module.init.definite.dispatch`).
    pub(crate) fn note_call(&mut self, def: DefId) {
        self.fact_call(def);
        let lookup = self.cx.lookup;
        let Some(item) = lookup.item(def) else { return };
        let ItemData::Method { owner, .. } = &item.data else {
            return;
        };
        if matches!(
            lookup.item(*owner).map(|o| &o.data),
            Some(ItemData::Trait(_))
        ) {
            self.fact_dispatch(def);
        }
    }

    /// A call of the trait method `method` whose impl choice is `choice`
    /// (`module.init.definite.dispatch`): a written impl of this module
    /// reaches its own method of that name, an impl of another module
    /// with nothing to dispatch reaches nothing here, and a bound, a trait
    /// value, a compiler-supplied impl or a choice still waiting reaches
    /// every implementation of the method in the module, as
    /// [`Self::note_call`] records. One probe for a chosen impl, where
    /// every call dispatched to every impl of the method.
    pub(crate) fn note_method_call(&mut self, method: DefId, choice: (ChoiceKind, u32)) {
        let lookup = self.cx.lookup;
        let chosen = (choice.0 == ChoiceKind::Impl)
            .then(|| DefId::from_raw(choice.1))
            .filter(|d| *d != DefId::NONE);
        let Some(impl_def) = chosen else {
            return self.note_call(method);
        };
        self.fact_call(method);
        crate::work::scan_work(1);
        let Some(item) = lookup.item(method) else {
            return;
        };
        if lookup.own_index.contains_key(&impl_def) {
            let cx = self.cx;
            let reached = cx
                .init
                .borrow_mut()
                .impl_methods
                .get_or_insert_with(|| ImplMethods::of(cx))
                .by_impl
                .get(&(impl_def, item.name))
                .copied();
            // An impl that leaves the method to the trait's default
            // reaches the default, `method` itself.
            if let Some(m) = reached {
                self.fact_call(m);
            }
            return;
        }
        // An impl of another module has no body here; a generic one
        // reaches this module through the impls its bounds take.
        if matches!(
            lookup.item(impl_def).map(|i| &i.data),
            Some(ItemData::Impl {
                kind: ImplKind::Written,
                ..
            })
        ) && lookup.item(impl_def).is_some_and(|i| i.generics.is_empty())
        {
            return;
        }
        self.note_call(method);
    }

    /// Records that a body took the implementation `ev` of `trait_`, which
    /// calls its methods now, as an operator, an interpolation, a `for`
    /// or a `?` does, or later, as a generic function does with a bound
    /// (`module.init.definite.implicit`). `None`: not decided yet. A
    /// written impl of this module is reached by name; an implementation
    /// that is not known reaches every impl of the traits it needs.
    pub(crate) fn note_impl_use(&mut self, trait_: DefId, ev: Option<&Evidence>) {
        let Some(Evidence::Impl { row, .. }) = ev else {
            if !matches!(ev, Some(Evidence::Builtin(_) | Evidence::Poison)) {
                self.fact_dispatch(trait_);
            }
            return;
        };
        let cx = self.cx;
        let Some(table) = cx.impl_table(row.module) else {
            return self.fact_dispatch(trait_);
        };
        let at = row.row as usize;
        if row.module == OWN_TABLE
            && let Some(ItemData::Impl {
                kind: ImplKind::Written | ImplKind::Error,
                methods,
                ..
            }) = cx.lookup.item(table.def[at]).map(|i| &i.data)
        {
            for m in methods {
                self.fact_call(m.1);
            }
            return;
        }
        // An impl of another module has no body here, but a module cycle
        // orders its statements through every module's bodies
        // (`module.init.cycle.dependency`): its methods are calls, as a
        // list literal's builder calls `FromListLiteral`'s. Beyond that,
        // it reaches this module only through the types it is generic over.
        if row.module != OWN_TABLE {
            if let Some(ItemData::Impl { methods, .. }) =
                cx.lookup.item(table.def[at]).map(|i| &i.data)
            {
                for m in methods {
                    self.fact_call(m.1);
                }
            }
            if table.plan[at].is_empty() {
                return;
            }
        }
        self.fact_dispatch(trait_);
        for step in &table.plan[at] {
            if let PlanStep::Bound { trait_, .. } | PlanStep::Bind { trait_, .. } = step {
                self.fact_dispatch(*trait_);
            }
        }
    }
}

/// `module.init.definite`: each top-level statement's transitive read set
/// (through the module's call graph) holds only bindings initialized by
/// an earlier statement. Reports `top-level-read-before-initialization`.
pub fn definite_init(
    cx: &BodyCx<'_>,
    stmts: &[NodeRef<'_>],
    per_stmt: &[StmtSummary],
    diags: &mut DiagBuf,
) {
    let init = cx.init.borrow();
    let at: HashMap<DefId, u32> = init.globals.values().map(|g| (g.def, g.stmt)).collect();
    // The call graph: each body's callees, and each dispatch key named
    // by a body or a statement with the methods it reaches, listed once
    // per key. O(facts + the methods of the keys named).
    let mut callers: HashMap<CallNode, Vec<CallNode>> = HashMap::default();
    let mut keys: HashSet<DefId> = HashSet::default();
    for (d, f) in &init.facts {
        for c in f.callees() {
            callers.entry(c).or_default().push(CallNode::Body(*d));
        }
        keys.extend(f.dispatch.iter().copied());
    }
    keys.extend(
        per_stmt
            .iter()
            .flat_map(|s| s.facts.dispatch.iter().copied()),
    );
    let reached: HashMap<DefId, Vec<DefId>> = init.with_impl_methods(cx, |index| {
        keys.iter()
            .map(|&k| (k, index.reached(cx, k).to_vec()))
            .collect()
    });
    for (k, ms) in &reached {
        for m in ms {
            (callers.entry(CallNode::Body(*m)).or_default()).push(CallNode::Dispatch(*k));
        }
    }
    // The latest statement among the bindings each node reads, through
    // its calls: its callees' values pushed to the callers, so a
    // statement is tested without walking the graph again.
    let mut latest: HashMap<CallNode, u32> = HashMap::default();
    let mut work = Vec::new();
    for (d, f) in &init.facts {
        if let Some(m) = f.reads.iter().filter_map(|g| at.get(g)).max() {
            latest.insert(CallNode::Body(*d), *m);
            work.push(CallNode::Body(*d));
        }
    }
    while let Some(d) = work.pop() {
        let v = latest[&d];
        for c in callers.get(&d).into_iter().flatten() {
            if latest.get(c).is_none_or(|x| *x < v) {
                latest.insert(*c, v);
                work.push(*c);
            }
        }
    }
    for ((i, f), s) in (0u32..).zip(per_stmt.iter().map(|s| &s.facts)).zip(stmts) {
        let worst = f
            .reads
            .iter()
            .filter_map(|g| at.get(g))
            .chain(f.callees().filter_map(|c| latest.get(&c)))
            .max();
        if worst.is_none_or(|w| *w < i) {
            continue;
        }
        // Only an error names the binding: the earliest one, by statement.
        let mut seen = HashSet::default();
        let mut reads = f.reads.clone();
        let mut work: Vec<CallNode> = f.callees().collect();
        while let Some(d) = work.pop() {
            if !seen.insert(d) {
                continue;
            }
            match d {
                CallNode::Body(d) => {
                    if let Some(ff) = init.facts.get(&d) {
                        reads.extend(ff.reads.iter().copied());
                        work.extend(ff.callees());
                    }
                }
                CallNode::Dispatch(k) => {
                    let ms = reached.get(&k).into_iter().flatten();
                    work.extend(ms.map(|m| CallNode::Body(*m)));
                }
            }
        }
        // The earliest late binding, by statement then name: a stable choice.
        let seg = |d: &DefId| {
            cx.names
                .paths
                .segment(hd_base::PathId::from_raw(d.raw()))
                .to_owned()
        };
        let mut late: Vec<(u32, String)> = reads
            .iter()
            .filter_map(|g| at.get(g).filter(|s| **s >= i).map(|s| (*s, seg(g))))
            .collect();
        late.sort_stable();
        if let Some((_, late)) = late.first() {
            let msg = format!("this statement reads `{late}` before its initialization");
            diags.error(
                Code::TopLevelReadBeforeInitialization,
                cx.src.span(*s),
                &msg,
            );
        }
    }
}
