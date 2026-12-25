//! Bodies a ported check stage gave (#3384, `crates/hd_tir/DESIGN.md`
//! §4.13.1 "The Check Stage Frame"). The stage hands back finished TIR in
//! its wire form, and [`crate::body::check_fn_body`], which every check of
//! a declared function goes through, takes it in place of its own check.
//! What makes a default's value, a generated method or a function's facts
//! asks for its body too ([`Part`]).
//! So a caller, the inference of omitted rows and the module's summaries
//! read a ported body as they read a Rust one.

use hd_base::wire::Reader;
use hd_base::work::Counter;
use hd_base::{DefId, HashMap, HashSet, NodeIdx, NotImplemented, Span, Stage, StageResult, Symbol};
use hd_diag::{Code, DiagBuf, FixSafety};
use hd_resolve::{ImplKind, ItemData};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::Body;
use hd_tir::ir::{BodyKind, Callee, ChoiceKind, PlaceRoot, Tag, VerifyError};
use hd_types::wire::{Beside, ImplUse, Tables};
use hd_types::{Ty, TyData};

use crate::body::BodyCx;
use crate::comparison::SourceFacts;
use crate::init::{Global, InitFacts, StmtSummary};
use crate::opt_ins::Derived;
use crate::results::{Inferred, RowFacts};
use crate::tests::{TestReg, TestsOut};

/// The node of a module's `Init` body: the file's root.
const ROOT: NodeIdx = NodeIdx::from_raw(0);

/// What a body is of its definition (`selfhost/src/check/part.hd`). The
/// order is the frame's: a new one is added at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// A function's or a method's, at its declaration's node, or a
    /// forwarding method's, which has none.
    Function,
    /// A default's value, at its expression's node.
    Default,
    /// The message, the cause and the `From` conversion that `@error`
    /// generates, without a node.
    ErrorMessage,
    ErrorCause,
    ErrorFrom,
    /// The facts of one place that a derivation sees, at the declaration of
    /// its type.
    Derived,
    /// The module's initialization, at the file's root.
    Init,
    /// The facts of a function, at its declaration's node.
    Facts,
    /// The facts of one place of a declaration, or of none, checked for
    /// their errors, at the node of the first.
    DeclarationFacts,
    /// The `annotate` lines of a declaration, at its node, checked likewise.
    AnnotateCheck,
    /// A test case's, at its registration's call.
    TestCase,
}

impl Part {
    const ALL: [Part; 11] = [
        Part::Function,
        Part::Default,
        Part::ErrorMessage,
        Part::ErrorCause,
        Part::ErrorFrom,
        Part::Derived,
        Part::Init,
        Part::Facts,
        Part::DeclarationFacts,
        Part::AnnotateCheck,
        Part::TestCase,
    ];

    #[must_use]
    pub fn from_u8(v: u8) -> Option<Part> {
        Self::ALL.get(usize::from(v)).copied()
    }
}

/// Which body of a module: a `@cfg` pair shares its definition, and only its
/// node tells the two apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub def: DefId,
    pub part: Part,
    /// [`NodeIdx::NONE`] for a body that the source does not write.
    pub node: NodeIdx,
}

/// What a stage gave of one module: its bodies, and its errors that belong
/// to no body.
#[derive(Debug, Default)]
pub struct Ported {
    head: Heading,
    bodies: HashMap<Key, Given>,
    /// The keys of `bodies` that are the facts of a derivation, in the
    /// frame's order.
    facts: Vec<Key>,
}

/// What a stage gave of a module besides its bodies.
#[derive(Debug, Default)]
pub struct Heading {
    /// The errors of its declarations, which belong to no body.
    pub errors: Vec<Row>,
    /// Why some declaration of the module is not judged, when one is not.
    pub left: Option<String>,
    pub derived: Derivations,
    /// The test cases of its registrations, when the job asked for them.
    pub cases: Option<Cases>,
    /// What the linter reads of its headers and of the bodies that the stage
    /// checked, when the job asked for it.
    pub noted: Option<SourceFacts>,
    pub hosts: Hosts,
}

/// What the check of a module's host capability traits gives beside the
/// module's own errors (`selfhost/src/check/give.hd`, `write_hosts`).
#[derive(Debug, Default)]
pub struct Hosts {
    /// The errors at another module's traits, each at a slot of a definition.
    pub elsewhere: Vec<(DefId, u32, Code, String)>,
    /// The sequences that the methods' parameters lend, by method
    /// ([`Inferred::spans`]).
    pub lent: Vec<Inferred>,
}

impl Hosts {
    /// Reads what `write_hosts` wrote. `None` when it does not read.
    #[must_use]
    pub fn read(r: &mut Reader<'_>, tables: &Tables) -> Option<Hosts> {
        let mut out = Hosts::default();
        for _ in 0..r.count() {
            let (def, slot) = (tables.def(r.u32())?, r.u32());
            let code = Code::from_name(r.str())?;
            out.elsewhere.push((def, slot, code, r.str().to_owned()));
        }
        for _ in 0..r.count() {
            let def = tables.def(r.u32())?;
            let lent = (u16::try_from(r.u32()).ok()?, tables.ty(r.u32())?);
            // A method's parameters follow each other.
            match out.lent.last_mut().filter(|i| i.def == def) {
                Some(i) => i.spans.push(lent),
                None => out.lent.push(Inferred {
                    def,
                    ret: None,
                    row: None,
                    spans: vec![lent],
                }),
            }
        }
        r.ok().then_some(out)
    }
}

/// What a module's derivations add to it (`selfhost/src/check/give.hd`,
/// `write_derived`).
#[derive(Debug)]
pub enum Derivations {
    /// Why this checker makes it all instead.
    Left(String),
    /// The methods, in the bytes of `hd_resolve::encode_items`, and the wire
    /// form of the body of each. The bodies of the facts that they read are
    /// the module's of [`Part::Derived`].
    Made {
        items: Vec<u8>,
        bodies: Vec<Vec<u8>>,
    },
}

impl Default for Derivations {
    fn default() -> Derivations {
        Derivations::Left("no stage gave them".to_owned())
    }
}

/// The test cases of a module (`selfhost/src/check/give.hd`, `write_cases`).
/// The body of each is the module's of [`Part::TestCase`].
#[derive(Debug, Default)]
pub struct Cases {
    /// The errors of its registrations, which belong to no body.
    errors: Vec<Row>,
    /// Each case, with the node of its registration.
    found: Vec<(TestReg, NodeIdx)>,
    /// The function of each case, in the bytes of
    /// `hd_resolve::encode_items`.
    items: Vec<u8>,
}

impl Cases {
    /// Reads what `write_cases` wrote. `None` when it does not read.
    #[must_use]
    pub fn read(r: &mut Reader<'_>) -> Option<Cases> {
        let errors = read_rows(r.blob())?;
        let mut found = Vec::new();
        for _ in 0..r.count() {
            let mut case = TestReg {
                name: r.str().to_owned(),
                kind: r.str().to_owned(),
                body: Some(r.str().to_owned()),
                ..TestReg::default()
            };
            let node = NodeIdx::from_raw(r.u32());
            case.at = r.u32();
            for option in [&mut case.ignore, &mut case.expect_panic] {
                *option = (r.u8() == 1).then(|| r.str().to_owned());
            }
            found.push((case, node));
        }
        let items = r.blob().to_vec();
        r.ok().then_some(Cases {
            errors,
            found,
            items,
        })
    }
}

/// How the stage's check of one body ended.
#[derive(Debug)]
pub enum Given {
    /// Its TIR's wire form, and that of what it has beside it
    /// ([`Beside`]). It has no diagnostic: hd's checker gives no warnings.
    Checked { tir: Vec<u8>, beside: Vec<u8> },
    /// The body has an error. The refusal is final: the Rust checker does
    /// not check it again.
    Refused(Refusal),
    /// Why the Rust checker takes the body.
    Declined(String),
}

/// What a refused body reported (`selfhost/src/check/report.hd`).
#[derive(Debug, Default)]
pub struct Refusal {
    /// Its errors, in source order.
    pub rows: Vec<Row>,
    /// Why the rest of the body was not checked, when it was not.
    pub partial: Option<String>,
    /// The definition whose error the body is refused for, when it has none
    /// of its own: the body's own when it met a declaration that has one.
    pub cause: Option<DefId>,
}

/// One error of a body, its spans in the body's file.
#[derive(Debug)]
pub struct Row {
    code: Code,
    at: (u32, u32),
    message: String,
    fixes: Vec<Fix>,
}

#[derive(Debug)]
struct Fix {
    title: String,
    safety: FixSafety,
    edits: Vec<(u32, u32, String)>,
}

/// The diagnostics that `encode_rows` of `selfhost/src/check/report.hd`
/// wrote. `None` when they do not read or a code is unknown.
#[must_use]
pub fn read_rows(bytes: &[u8]) -> Option<Vec<Row>> {
    let mut r = Reader::new(bytes);
    let mut rows = Vec::new();
    for _ in 0..r.count() {
        let code = Code::from_name(r.str())?;
        let at = (r.u32(), r.u32());
        let message = r.str().to_owned();
        let mut fixes = Vec::new();
        for _ in 0..r.count() {
            let title = r.str().to_owned();
            let safety = if r.u8() == 1 {
                FixSafety::Exact
            } else {
                FixSafety::Suggestion
            };
            let mut edits = Vec::new();
            for _ in 0..r.count() {
                let (lo, hi) = (r.u32(), r.u32());
                edits.push((lo, hi, r.str().to_owned()));
            }
            fixes.push(Fix {
                title,
                safety,
                edits,
            });
        }
        rows.push(Row {
            code,
            at,
            message,
            fixes,
        });
    }
    (r.ok() && r.at_end()).then_some(rows)
}

impl Ported {
    /// A module with no body yet.
    #[must_use]
    pub fn new(head: Heading) -> Ported {
        Ported {
            head,
            ..Ported::default()
        }
    }

    /// The linter's facts of the module, but for those of the bodies left to
    /// this checker, which notes them itself.
    #[must_use]
    pub fn noted(&self) -> Option<&SourceFacts> {
        self.head.noted.as_ref()
    }

    /// Whether the stage judged every declaration of the module: what it
    /// reports is then all that is wrong with them, and this checker's own
    /// findings are not reported. Else its errors are not, so that none
    /// shows twice, and this checker judges the module's declarations.
    #[must_use]
    pub fn judged(&self) -> bool {
        self.head.left.is_none()
    }

    /// Why the stage left the module's declarations to this checker.
    #[must_use]
    pub fn left(&self) -> Option<&str> {
        self.head.left.as_deref()
    }

    /// What the check of its host capability traits gives beside its own
    /// errors, when the stage judged the module.
    #[must_use]
    pub fn hosts(&self) -> Option<&Hosts> {
        self.judged().then_some(&self.head.hosts)
    }

    /// Reports the module's errors that belong to no body. With one, the
    /// module is refused, whatever its bodies are.
    pub fn report_errors(&self, cx: &BodyCx<'_>, diags: &mut DiagBuf) {
        report(cx, &self.head.errors, diags);
    }

    /// Keeps how a body ended; `false` when the stage gave another for
    /// `key`. Of the bodies of one key that it declined, as those of a name
    /// declared twice, the first stays.
    #[must_use]
    pub fn add(&mut self, key: Key, given: Given) -> bool {
        if let Some(first) = self.bodies.get(&key) {
            return matches!((first, &given), (Given::Declined(_), Given::Declined(_)));
        }
        if key.part == Part::Derived && matches!(given, Given::Checked { .. }) {
            self.facts.push(key);
        }
        self.bodies.insert(key, given);
        true
    }

    /// Whether every body refused without an error of its own names one of
    /// the module that has an error, or itself for a declaration's, so that
    /// none is refused in silence. A run whose bodies were refused and that
    /// has no error is a compiler bug (`Run::settle_poison`).
    /// Cost: one pass over the refused bodies.
    #[must_use]
    pub fn refusals_shown(&self) -> bool {
        let refused = || {
            self.bodies.iter().filter_map(|(key, given)| match given {
                Given::Refused(refusal) => Some((key.def, refusal)),
                Given::Checked { .. } | Given::Declined(_) => None,
            })
        };
        let erring: HashSet<DefId> = refused()
            .filter(|(def, refusal)| !refusal.rows.is_empty() || refusal.cause == Some(*def))
            .map(|(def, _)| def)
            .collect();
        refused().all(|(_, refusal)| {
            !refusal.rows.is_empty() || refusal.cause.is_some_and(|def| erring.contains(&def))
        })
    }

    /// Why the stage left the body of `key` to the Rust checker.
    #[must_use]
    pub fn declined(&self, key: Key) -> Option<&str> {
        match self.bodies.get(&key)? {
            Given::Declined(why) => Some(why),
            Given::Checked { .. } | Given::Refused(_) => None,
        }
    }
}

/// Reports `rows`, each an error, in the file of `cx`.
fn report(cx: &BodyCx<'_>, rows: &[Row], diags: &mut DiagBuf) {
    let file = cx.src.span(cx.src.root()).file;
    let span = |(lo, hi): (u32, u32)| Span { file, lo, hi };
    for row in rows {
        diags.error(row.code, span(row.at), &row.message);
        for fix in &row.fixes {
            let edits: Vec<(Span, &str)> = fix
                .edits
                .iter()
                .map(|(lo, hi, text)| (span((*lo, *hi)), text.as_str()))
                .collect();
            diags.add_fix(&fix.title, fix.safety, &edits);
        }
    }
}

/// The body the stage gave for `key`, with what a check of it gives: its
/// result type, the inferred one if its declaration omits it, and its row
/// facts. `None` when the stage declined it, or when a tool collects the
/// check's source facts and the stage gave none.
///
/// A refused body has reported its errors to `diags` and is one poison
/// value, its result too, as one that ran out of fuel is
/// ([`crate::body::too_complex`]). A body that does not read back as its
/// definition's is a bug of the stage. Cost: one decode of the body and one
/// pass over it.
pub(crate) fn body(
    cx: &BodyCx<'_>,
    key: Key,
    diags: &mut DiagBuf,
) -> StageResult<Option<(Body, Ty, RowFacts)>> {
    let (body, beside) = match read(cx, key, diags)? {
        None => return Ok(None),
        Some(Answer::Checked(body, beside)) => (body, beside),
        Some(Answer::Refused(body)) => {
            // Its error is reported: what it calls is not known.
            if let Some(template) = template_of(cx, key.def) {
                crate::results::note_structure_read(cx, template);
            }
            let facts = RowFacts {
                fuel_left: Some(cx.fuel),
                ..RowFacts::default()
            };
            return Ok(Some((body, Ty::POISON, facts)));
        }
    };
    let def = key.def;
    // An omitted result is the one the body gave.
    let ret = body
        .value_ty(body.sub_root[0])
        .ok_or_else(|| bug(cx, def, "its body has no root block"))?;
    note_template(cx, &body);
    let facts = facts_of(cx, &body, 0..body.len(), &beside.taken);
    cx.init.borrow_mut().facts.insert(def, facts);
    let facts = RowFacts {
        used: cx.names.pool.row_data(beside.row),
        fuel_left: Some(cx.fuel),
    };
    Ok(Some((body, ret, facts)))
}

/// The template that `def` is a method of.
fn template_of(cx: &BodyCx<'_>, def: DefId) -> Option<DefId> {
    let ItemData::Method { owner, .. } = &cx.lookup.item(def)?.data else {
        return None;
    };
    let ItemData::Impl { kind, .. } = &cx.lookup.item(*owner)?.data else {
        return None;
    };
    matches!(
        kind,
        ImplKind::Template | ImplKind::TupleTemplate | ImplKind::UnionTemplate
    )
    .then_some(*owner)
}

/// Notes what the module's checks ask of a template's body, as
/// [`crate::ck::Ck`] does while it checks one: that it calls `Structure`'s
/// `walk`, `describe` or `build` (`annot.template.body`), and each callable
/// it names (`module.package.template-private.result`). Cost: one lookup for
/// a body of no template, one pass over the instructions for a template's.
fn note_template(cx: &BodyCx<'_>, body: &Body) {
    let Some(owner) = template_of(cx, body.item) else {
        return;
    };
    for x in 0..body.len() {
        // Another instruction's words are no record of a callee.
        let callee = body.tags[x].is_call().then(|| body.callee(x)).flatten();
        let named = match callee {
            Some(Callee::Item { def, .. }) => def,
            Some(Callee::TraitMethod { trait_, method, .. }) => {
                if trait_ == cx.names.known.structure
                    && (cx.lookup.item(method)).is_some_and(|m| {
                        matches!(cx.names.syms.resolve(m.name), "walk" | "describe" | "build")
                    })
                {
                    crate::results::note_structure_read(cx, owner);
                }
                method
            }
            None if body.tags[x] == Tag::ItemRef => item_named(body, x),
            None => continue,
        };
        cx.results.borrow_mut().template_names(cx, named);
    }
}

/// A stage's stop on `def`: `why`.
fn bug(cx: &BodyCx<'_>, def: DefId, why: &str) -> NotImplemented {
    let path = cx.names.path(def);
    NotImplemented::bug(
        Stage::Body,
        format!("the ported `check` stage failed on `{path}`: {why}"),
    )
}

/// What the instructions `insts` of `body` and the implementations `taken`
/// that its calls take for their callees' bounds may read, write and run
/// (`module.init.definite`, `module.init.cycle.dependency`), as
/// [`crate::ck::Ck`] notes them while it checks: a chosen implementation's
/// methods, and every one of the module where the choice is a bound's or a
/// trait value's. Cost: one pass over the instructions, and one visit of
/// each method of the implementations taken.
fn facts_of(
    cx: &BodyCx<'_>,
    body: &Body,
    insts: std::ops::Range<usize>,
    taken: &[ImplUse],
) -> InitFacts {
    let mut facts = InitFacts::default();
    for x in insts {
        match assigned_binding(body, x) {
            Some(def) => {
                facts.writes.insert(def);
            }
            None => crate::crossing::add_read(body, x, &mut facts),
        }
        let tag = body.tags[x];
        if tag == Tag::ItemRef {
            facts.calls.insert(item_named(body, x));
        }
        // A default's record is its body and its type arguments.
        if tag == Tag::DefaultCall
            && let [def, _] = *body.record(body.data[x][0])
        {
            facts.calls.insert(DefId::from_raw(def));
        }
        if !tag.is_call() {
            continue;
        }
        match body.callee(x) {
            Some(Callee::Item { def, .. }) => {
                facts.calls.insert(def);
            }
            Some(Callee::TraitMethod { method, choice, .. }) => {
                facts.calls.insert(method);
                let name = cx.lookup.item(method).map(|m| m.name);
                match choice {
                    (ChoiceKind::Impl, d) => {
                        let run = |m: Symbol| Some(m) == name;
                        take_impl(cx, DefId::from_raw(d), method, run, &mut facts);
                    }
                    (ChoiceKind::Builtin, _) => {}
                    (ChoiceKind::Bound | ChoiceKind::TraitValue, _) => {
                        facts.dispatch.insert(method);
                    }
                }
            }
            None => {}
        }
    }
    for u in taken {
        if u.impl_ == DefId::NONE {
            facts.dispatch.insert(u.trait_);
        } else {
            take_impl(cx, u.impl_, u.trait_, |_| true, &mut facts);
        }
    }
    facts
}

/// The function whose value the `ItemRef` instruction `x` of `b` is.
fn item_named(b: &Body, x: usize) -> DefId {
    DefId::from_raw(b.record(b.data[x][0])[0])
}

/// The top-level binding that instruction `x` of `b` stores as a whole: a
/// write and no read.
fn assigned_binding(b: &Body, x: usize) -> Option<DefId> {
    let place = (b.tags[x] == Tag::Store)
        .then(|| b.decode_place(b.data[x][0]))
        .flatten()?;
    match place.root {
        PlaceRoot::Global(def, _) if place.proj.is_empty() => Some(def),
        _ => None,
    }
}

/// Adds the methods that `run` names of the implementation `def`. What the
/// compiler or a macro writes for it, and what the bounds of its parameters
/// take, are not followed: such a one reaches every implementation of the
/// module that `key`, its trait or a method of it, and the traits of those
/// bounds have.
fn take_impl(
    cx: &BodyCx<'_>,
    def: DefId,
    key: DefId,
    run: impl Fn(Symbol) -> bool,
    facts: &mut InitFacts,
) {
    let Some(item) = cx.lookup.item(def) else {
        facts.dispatch.insert(key);
        return;
    };
    let ItemData::Impl { methods, kind, .. } = &item.data else {
        facts.dispatch.insert(key);
        return;
    };
    facts
        .calls
        .extend(methods.iter().filter(|m| run(m.0)).map(|m| m.1));
    let written = matches!(kind, ImplKind::Written | ImplKind::Error);
    if written && (cx.lookup.own_index.contains_key(&def) || item.generics.is_empty()) {
        return;
    }
    facts.dispatch.insert(key);
    for bound in item.generics.iter().flat_map(|g| &g.bounds) {
        if let TyData::TraitValue { def, .. } = cx.names.pool.get(*bound) {
            facts.dispatch.insert(def);
        }
    }
}

/// [`body`] of a method `def` that the compiler writes, the part `part` of
/// what makes it.
pub(crate) fn generated(
    cx: &BodyCx<'_>,
    def: DefId,
    part: Part,
    diags: &mut DiagBuf,
) -> StageResult<Option<Body>> {
    let node = NodeIdx::NONE;
    Ok(body(cx, Key { def, part, node }, diags)?.map(|(b, ..)| b))
}

/// [`body`] of the facts `key`, which the stage checks as a default is: a
/// `Fact` body, whose panic names `label`, or the label that the stage gave.
pub(crate) fn facts(
    cx: &BodyCx<'_>,
    key: Key,
    label: Option<&str>,
    diags: &mut DiagBuf,
) -> StageResult<Option<Body>> {
    let given = body(cx, key, diags).inspect_err(|e| {
        // A caller that wants no body drops this error: the log keeps it.
        let item = || format!("{} {:?}", cx.names.path(key.def), key.part);
        hd_base::stage_log::left("check", item, &e.what);
    })?;
    Ok(given.map(|(mut b, ..)| {
        b.kind = BodyKind::Fact;
        if let Some(label) = label {
            b.label = label.into();
        }
        b
    }))
}

/// What the derivations of the module add to it, or `None` when the stage
/// left them to this checker. A fact with an error has reported it as its
/// declaration's. Cost: one decode of each body.
pub fn derived(cx: &BodyCx<'_>) -> StageResult<Option<Derived>> {
    let Some(ported) = cx.ported else {
        return Ok(None);
    };
    let (items, bodies) = match &ported.head.derived {
        Derivations::Made { items, bodies } => (items, bodies),
        Derivations::Left(why) => {
            hd_base::stage_log::left("check", || format!("{} derivations", cx.file_name), why);
            return Ok(None);
        }
    };
    let torn = |what: &str| {
        NotImplemented::bug(
            Stage::Body,
            format!(
                "the ported `check` stage failed on the derivations of {}: {what}",
                cx.file_name
            ),
        )
    };
    let mut out = Derived::default();
    for key in &ported.facts {
        if let Some(b) = facts(cx, *key, None, &mut DiagBuf::default())? {
            out.bodies.push(b);
        }
    }
    let names = &cx.names;
    (out.items, _) =
        hd_resolve::decode_items(names, items).ok_or_else(|| torn("its methods do not read"))?;
    if out.items.len() != bodies.len() {
        return Err(torn("a method has no body"));
    }
    for (item, tir) in out.items.iter().zip(bodies) {
        let body = hd_tir::wire::read_body(tir, names.pool, names.paths, names.syms)
            .filter(|b| b.item == item.def)
            .ok_or_else(|| bug(cx, item.def, "its body does not read"))?;
        out.bodies.push(body);
    }
    hd_base::work::add(Counter::StageBodies, bodies.len() as u64);
    Ok(Some(out))
}

/// The test cases of `module`, as [`crate::tests::check_tests`] gives them,
/// or `None` when the stage left one of them to this checker, which then
/// takes them all. Cost: one decode of each body.
pub fn cases(
    cx: &BodyCx<'_>,
    module: &str,
    diags: &mut DiagBuf,
) -> StageResult<Option<TestsOut>> {
    let Some((ported, cases)) = cx.ported.and_then(|p| Some((p, p.head.cases.as_ref()?))) else {
        return Ok(None);
    };
    let names = &cx.names;
    let keys: Vec<Key> = (cases.found.iter())
        .map(|(case, node)| Key {
            def: names.item(module, case.body.as_deref().unwrap_or_default()),
            part: Part::TestCase,
            node: *node,
        })
        .collect();
    let left = keys.iter().find_map(|key| match ported.declined(*key) {
        None if ported.bodies.contains_key(key) => None,
        why => Some((key.def, why.unwrap_or("the frame has no body"))),
    });
    if let Some((def, why)) = left {
        hd_base::stage_log::left("check", || format!("{} TestCase", names.path(def)), why);
        return Ok(None);
    }
    report(cx, &cases.errors, diags);
    let mut out = TestsOut::default();
    for (key, (case, _)) in keys.into_iter().zip(&cases.found) {
        let Some((b, ..)) = body(cx, key, diags)? else {
            return Ok(None);
        };
        out.bodies.push(b);
        out.regs.push(case.clone());
    }
    (out.items, _) = hd_resolve::decode_items(names, &cases.items).ok_or_else(|| {
        let what = format!(
            "the ported `check` stage failed on the test cases of {}: their functions do not read",
            cx.file_name
        );
        NotImplemented::bug(Stage::Body, what)
    })?;
    Ok(Some(out))
}

/// What the stage answers for a body.
enum Answer {
    Checked(Body, Beside),
    /// One poison value: its errors are reported.
    Refused(Body),
}

/// How the body of `key` ended, or `None` when the stage declined it.
fn read(cx: &BodyCx<'_>, key: Key, diags: &mut DiagBuf) -> StageResult<Option<Answer>> {
    let Some(ported) = cx.ported else {
        return Ok(None);
    };
    let def = key.def;
    let item = || format!("{} {:?}", cx.names.path(def), key.part);
    let Some(given) = ported.bodies.get(&key) else {
        hd_base::stage_log::left("check", item, "the frame has no body");
        return Ok(None);
    };
    // A tool wants facts of the body that the stage did not note.
    if cx.source_facts.is_some() && ported.head.noted.is_none() {
        return Ok(None);
    }
    let (tir, beside) = match given {
        Given::Declined(why) => {
            hd_base::stage_log::left("check", item, why);
            return Ok(None);
        }
        Given::Refused(refusal) => {
            report(cx, &refusal.rows, diags);
            let kind = match key.part {
                Part::Default
                | Part::Facts
                | Part::Derived
                | Part::DeclarationFacts
                | Part::AnnotateCheck => BodyKind::Default,
                Part::Init => BodyKind::Init,
                Part::TestCase => BodyKind::TestCase,
                Part::Function | Part::ErrorMessage | Part::ErrorCause | Part::ErrorFrom => {
                    BodyKind::Fn
                }
            };
            let body = crate::body::poison_body((def, kind), key.node, cx.verify_tir)?;
            hd_base::work::add(Counter::StageBodies, 1);
            hd_base::stage_log::made();
            return Ok(Some(Answer::Refused(body)));
        }
        Given::Checked { tir, beside } => (tir, beside),
    };
    let names = &cx.names;
    let body = hd_tir::wire::read_body(tir, names.pool, names.paths, names.syms)
        .filter(|b| b.item == def)
        .ok_or_else(|| bug(cx, def, "its body does not read"))?;
    if cx.verify_tir {
        let errs = hd_tir::ir::verify_checked(&body);
        if !errs.is_empty() {
            return Err(VerifyError::bug(Stage::Body, "ported TIR verifier", &errs));
        }
    }
    let beside = hd_types::wire::read_beside(beside, names.pool, names.paths, names.syms)
        .ok_or_else(|| bug(cx, def, "what it has beside its body does not read"))?;
    let closures: HashMap<u32, usize> = if beside.crossing.is_empty() {
        HashMap::default()
    } else {
        (0..body.len())
            .filter(|&x| body.tags[x] == Tag::Closure && !body.is_instantiation(x))
            .map(|x| (body.data[x][0], x))
            .collect()
    };
    // One that no instruction makes any more is in code that is never run.
    let crossing: Vec<(usize, bool)> = (beside.crossing.iter())
        .filter_map(|(sub, send)| Some((*closures.get(sub)?, *send)))
        .collect();
    crate::crossing::note_roots(cx, &body, &crossing);
    note_dbg(cx, &body);
    hd_base::work::add(Counter::StageBodies, 1);
    hd_base::stage_log::made();
    Ok(Some(Answer::Checked(body, beside)))
}

/// Notes each reference to `dbg` that `body` holds, which a release build
/// rejects (`module.dbg.release`). Cost: one pass over the instructions.
fn note_dbg(cx: &BodyCx<'_>, body: &Body) {
    let dbg = cx.names.known.dbg;
    for x in 0..body.len() {
        let tag = body.tags[x];
        let call = tag.is_call();
        let named = if call {
            matches!(body.callee(x), Some(Callee::Item { def, .. }) if def == dbg)
        } else {
            tag == Tag::ItemRef && item_named(body, x) == dbg
        };
        if named && body.syn[x] != NodeIdx::NONE {
            cx.note_dbg(cx.src.parse.tree.node(body.syn[x]), call);
        }
    }
}

/// The `Init` body the stage gave for `item`, the initialization of
/// `module` by its statements `stmts`, with each statement's summary, as
/// [`crate::init::check_init`] gives them. The stage writes it at node 0,
/// the file's root, which declares no function.
///
/// The body does not say what each statement added or how a binding is
/// written, so this reads them:
///
/// - a statement's first instruction is the first one of its own nodes or
///   of a later statement's, since the statements are checked in order;
/// - its facts are those of its instructions, without its own bindings,
///   which its stores make and a chain reads back;
/// - a binding's type is the one its store or its constant value has, and
///   its form is its pattern's.
///
/// Statements with an error have reported it to `diags`; their body is a
/// poison value, and each binding whose type is not known is poison too
/// (`crate::init::check_init`).
///
/// `None` when the stage declined the module, or when `stmts` leaves out a
/// statement the stage saw, as a test's registration is unless the job asked
/// for the test cases. Nothing of the
/// module's state has changed then. Cost: one pass over the body and one
/// over the statements' patterns.
pub(crate) fn init(
    cx: &BodyCx<'_>,
    item: DefId,
    module: &str,
    stmts: &[NodeRef<'_>],
    diags: &mut DiagBuf,
) -> StageResult<Option<(Body, Vec<StmtSummary>)>> {
    let key = Key {
        def: item,
        part: Part::Init,
        node: ROOT,
    };
    let given = cx.ported.and_then(|p| p.bodies.get(&key));
    let cases = cx.ported.is_some_and(|p| p.head.cases.is_some());
    if given.is_none() || !cases && crate::init::init_statements(&cx.src).len() != stmts.len() {
        return Ok(None);
    }
    let (body, beside) = match read(cx, key, diags)? {
        None => return Ok(None),
        Some(Answer::Checked(body, beside)) => (body, beside),
        Some(Answer::Refused(body)) => {
            crate::init::poison_bindings(cx, module, stmts);
            return Ok(Some((body, Vec::new())));
        }
    };
    let facts = statement_facts(cx, item, module, stmts, (&body, &beside.taken))?;
    let mut state = cx.init.borrow_mut();
    state.globals.extend(facts.globals);
    state.constant.extend(facts.constant);
    Ok(Some((body, facts.summaries)))
}

/// What the check of a module's statements records besides its `Init` body.
struct StatementFacts {
    globals: Vec<(Symbol, Global)>,
    constant: Vec<DefId>,
    summaries: Vec<StmtSummary>,
}

/// The facts of the `Init` body `body`, read from it and from its
/// statements' syntax, as [`init`] says.
fn statement_facts(
    cx: &BodyCx<'_>,
    item: DefId,
    module: &str,
    stmts: &[NodeRef<'_>],
    (body, taken): (&Body, &[ImplUse]),
) -> StageResult<StatementFacts> {
    let mut types: HashMap<DefId, Ty> = HashMap::default();
    types.extend(body.const_inits.iter().map(|c| (c.0, c.1)));
    types.extend(body.const_values.iter().map(|c| (c.0, c.1)));
    let constant: Vec<DefId> = types.keys().copied().collect();
    for x in 0..body.len() {
        if body.tags[x] == Tag::Store
            && let Some(p) = body.decode_place(body.data[x][0])
            && let PlaceRoot::Global(def, ty) = p.root
            && p.proj.is_empty()
        {
            types.entry(def).or_insert(ty);
        }
    }
    let end = body.sub_root[0] as usize;
    let mut firsts: Vec<usize> = Vec::with_capacity(stmts.len() + 1);
    for x in 0..end {
        let syn = body.syn[x];
        while syn != NodeIdx::NONE
            && (stmts.get(firsts.len())).is_some_and(|s| s.index().raw() <= syn.raw())
        {
            firsts.push(x);
        }
    }
    firsts.resize(stmts.len() + 1, end);
    let mut globals = Vec::new();
    let mut summaries = Vec::with_capacity(stmts.len());
    // The uses come in no order of the statements: one bucket for each.
    let mut by_stmt: Vec<Vec<ImplUse>> = vec![Vec::new(); stmts.len()];
    for u in taken {
        by_stmt
            .get_mut(u.stmt as usize)
            .ok_or_else(|| bug(cx, item, "an implementation is taken in no statement"))?
            .push(*u);
    }
    for (i, s) in stmts.iter().enumerate() {
        let mut facts = facts_of(cx, body, firsts[i]..firsts[i + 1], &by_stmt[i]);
        let stmt = hd_tir::ir::u32_of(i);
        for (name, mutable) in crate::init::statement_bindings(cx, *s) {
            let def = cx.names.item(module, cx.names.text(name));
            let ty = *types
                .get(&def)
                .ok_or_else(|| bug(cx, item, "a binding has no value"))?;
            facts.reads.remove(&def);
            facts.writes.remove(&def);
            let global = Global {
                def,
                ty,
                stmt,
                at: cx.src.span(*s).lo,
                short: s.kind() == SyntaxKind::ExprStmt,
                mutable,
            };
            globals.push((name, global));
        }
        let span = cx.src.span(*s);
        summaries.push(StmtSummary {
            first_inst: hd_tir::ir::u32_of(firsts[i]),
            lo: span.lo,
            hi: span.hi,
            facts,
        });
    }
    Ok(StatementFacts {
        globals,
        constant,
        summaries,
    })
}
