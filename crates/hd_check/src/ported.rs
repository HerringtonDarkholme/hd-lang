//! What hd's checker (`selfhost/src/check`, a job of the front stage) gave of
//! a module (`crates/hd_tir/DESIGN.md` §4.13.1 "The Check Stage Frame"): its
//! bodies as TIR in the wire form, its errors, and what the driver keeps of
//! it besides.

use std::sync::Arc;

use hd_base::BuildProfile;
use hd_base::SliceSort as _;
use hd_base::wire::Reader;
use hd_base::work::Counter;
use hd_base::{DefId, FileId, HashMap, HashSet, NodeIdx, NotImplemented, Span, Stage, StageResult};
use hd_diag::{Code, DiagBuf, FixSafety};
use hd_iface::lower::cfg_profile;
use hd_iface::{Item, Names, Src};
use hd_syntax::SyntaxKind;
use hd_tir::ir::{BodyKind, NONE, Tag, VerifyError};
use hd_tir::{Body, TirBuilder};
use hd_types::wire::Tables;
use hd_types::{RowId, Ty};

use crate::comparison::SourceFacts;
use crate::tests::TestReg;

/// One callable's inferred parts: what the module's items carry as its
/// result type and row (`crates/hd_tir/DESIGN.md` §4.13.1), and for a
/// C-bound method the sequences its parameters lend (`FnSig::spans`).
#[derive(Clone, Debug)]
pub struct Inferred {
    pub def: DefId,
    pub ret: Option<Ty>,
    pub row: Option<RowId>,
    pub spans: Vec<(u16, Ty)>,
}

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
    /// The keys of `bodies`, in the frame's order.
    order: Vec<Key>,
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
    /// What it gives an editor, when its job asks (`selfhost/src/ide`):
    /// bytes that only the front stage reads.
    pub told: Option<Vec<u8>>,
    pub hosts: Hosts,
    pub joint: Joint,
    pub summary: Summary,
}

/// An error at a slot of a definition, which may be another module's.
#[derive(Debug)]
pub struct Elsewhere {
    pub item: DefId,
    pub slot: u32,
    /// Where the slot is, when it is in the module's own source.
    pub at: Option<(u32, u32)>,
    pub code: Code,
    pub message: String,
    /// The implementation that `item` conflicts with, and where it is when
    /// it is in the module's own source.
    pub beside: Option<(DefId, Option<(u32, u32)>)>,
}

/// What the check of a module's host capability traits gives beside the
/// module's own errors (`selfhost/src/check/give.hd`, `write_hosts`).
#[derive(Debug, Default)]
pub struct Hosts {
    /// The errors at another module's traits, and those of two
    /// implementations that conflict.
    pub elsewhere: Vec<Elsewhere>,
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
            out.elsewhere.push(Elsewhere {
                item: tables.def(r.u32())?,
                slot: r.u32(),
                at: read_span(r),
                code: Code::from_name(r.str())?,
                message: r.str().to_owned(),
                beside: match r.u32() {
                    u32::MAX => None,
                    def => Some((tables.def(def)?, read_span(r))),
                },
            });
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

/// Reads what `write_span` of `give.hd` wrote.
fn read_span(r: &mut Reader<'_>) -> Option<(u32, u32)> {
    (r.u32() == 1).then(|| (r.u32(), r.u32()))
}

/// A module's part of the checks of its unit's modules together
/// (`selfhost/src/check/joint.hd`), which a `unit` job judges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Joint {
    /// Where each place that an error may be at starts and ends.
    pub places: Vec<(u32, u32)>,
    /// The part, which only that job reads. Empty when it says nothing.
    pub part: Vec<u8>,
}

impl Joint {
    /// Reads what `write_joint` wrote.
    #[must_use]
    pub fn read(r: &mut Reader<'_>) -> Joint {
        Joint {
            places: (0..r.count()).map(|_| (r.u32(), r.u32())).collect(),
            part: r.blob().to_vec(),
        }
    }
}

/// What the code of a module reads and runs (`selfhost/src/check/joined.hd`),
/// by which an `order` job orders the statements of a module cycle and a
/// `reach` job judges the package's crossing closures.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    /// Where each statement is, and where each crossing closure is.
    pub stmts: Vec<(u32, u32)>,
    pub roots: Vec<(u32, u32)>,
    /// The rest, which only the jobs read.
    pub part: Vec<u8>,
}

/// What the driver keeps of a module besides its bodies
/// (`selfhost/src/check/summary.hd`).
#[derive(Debug, Default)]
pub struct Summary {
    /// Its top-level bindings, in the order of their statements.
    pub bindings: Vec<Bound>,
    pub flow: Flow,
    /// Where it names `dbg`, and whether it calls it there.
    pub dbg: Vec<((u32, u32), bool)>,
    /// The results and rows that its items take from its bodies, and those
    /// that a remote implementation's callers see.
    pub inferred: Vec<Inferred>,
}

/// A top-level binding of a [`Summary`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    pub def: DefId,
    pub ty: Ty,
    pub stmt: u32,
    flags: u8,
}

impl Bound {
    /// Bound with `:=`.
    #[must_use]
    pub fn short(self) -> bool {
        self.flags & 1 != 0
    }

    /// Bound with `let mut`.
    #[must_use]
    pub fn mutable(self) -> bool {
        self.flags & 2 != 0
    }

    /// Something else than its own statement stores it.
    #[must_use]
    pub fn written(self) -> bool {
        self.flags & 8 != 0
    }
}

impl Summary {
    /// Reads what `write_summary` wrote with the tables `tables`. `None` when
    /// it does not read.
    #[must_use]
    pub fn read(bytes: &[u8], tables: &Tables) -> Option<Summary> {
        let r = &mut Reader::new(bytes);
        let def = |r: &mut Reader<'_>| tables.def(r.u32());
        let mut out = Summary::default();
        for _ in 0..r.count() {
            let def = def(r)?;
            // A binding whose value has an error has no type.
            let ty = match r.u32() {
                u32::MAX => Ty::POISON,
                row => tables.ty(row)?,
            };
            out.bindings.push(Bound {
                def,
                ty,
                stmt: r.u32(),
                flags: r.u8(),
            });
        }
        out.flow = Flow {
            stmts: (0..r.count()).map(|_| (r.u32(), r.u32())).collect(),
            roots: (0..r.count()).map(|_| (r.u32(), r.u32())).collect(),
            part: r.blob().to_vec(),
        };
        for _ in 0..r.count() {
            let at = (r.u32(), r.u32());
            out.dbg.push((at, r.u8() == 1));
        }
        for _ in 0..r.count() {
            let def = def(r)?;
            let ret = match r.u32() {
                u32::MAX => None,
                row => Some(tables.ty(row)?),
            };
            let row = match r.u32() {
                u32::MAX => None,
                row => Some(tables.row(row)?),
            };
            out.inferred.push(Inferred {
                def,
                ret,
                row,
                spans: Vec::new(),
            });
        }
        (r.ok() && r.at_end()).then_some(out)
    }
}

/// A module as the driver reads it ([`Ported::module`]).
#[derive(Default)]
pub struct Whole {
    /// Its initialization, its functions, the methods that `@error` and
    /// delegation write, its test cases, its defaults and its facts.
    pub bodies: Vec<Written>,
    /// Those of `@cfg` functions, by index.
    pub configured: Vec<(usize, BuildProfile)>,
    pub derived: Methods,
    /// The functions of its test cases, and each registration.
    pub cases: Vec<Item>,
    pub regs: Vec<TestReg>,
}

/// A body as the stage wrote it, which nothing decodes to store it.
pub struct Written {
    pub item: DefId,
    pub kind: BodyKind,
    /// Whether it has a hole or poison, which only an error explains.
    pub poisoned: bool,
    /// What [`hd_tir::wire::write_body`] writes of it.
    pub bytes: Arc<Vec<u8>>,
}

impl Written {
    /// The body of `item` that `bytes` hold, one of kind `kind` where the
    /// bytes say another. With `verify`, one decode of them, which has to
    /// write the same ones again.
    fn new(
        names: &Names<'_>,
        item: DefId,
        bytes: &Arc<Vec<u8>>,
        kind: Option<BodyKind>,
        verify: bool,
    ) -> StageResult<Written> {
        let torn = || bug(names, item, "its body does not read");
        let mut bytes = Arc::clone(bytes);
        let mut outline = hd_tir::wire::outline(&bytes).ok_or_else(torn)?;
        if let Some(kind) = kind.filter(|k| *k != outline.kind) {
            outline.set_kind(Arc::<Vec<u8>>::make_mut(&mut bytes), kind);
        }
        let written = Written {
            item,
            kind: outline.kind,
            poisoned: outline.poisoned,
            bytes,
        };
        if verify {
            let body = written.read(names).ok_or_else(torn)?;
            let errs = hd_tir::ir::verify_checked(&body);
            if !errs.is_empty() {
                return Err(VerifyError::bug(Stage::Body, "ported TIR verifier", &errs));
            }
            let again = hd_tir::wire::write_body(&body, names.pool, names.paths, names.syms)?;
            if again != *written.bytes || body.kind != written.kind {
                return Err(bug(names, item, "its bytes are not its body's"));
            }
        }
        hd_base::work::add(Counter::StageBodies, 1);
        hd_base::stage_log::made();
        Ok(written)
    }

    /// The body itself; `None` when the stage wrote it wrong. Cost: one
    /// decode.
    #[must_use]
    pub fn read(&self, names: &Names<'_>) -> Option<Body> {
        hd_tir::wire::read_body(&self.bytes, names.pool, names.paths, names.syms)
            .filter(|b| b.item == self.item)
    }

    /// The syntax node of each of its instructions.
    #[must_use]
    pub fn nodes(&self) -> Vec<NodeIdx> {
        self.locations().map_or_else(Vec::new, |at| at.syn)
    }

    #[must_use]
    pub fn locations(&self) -> Option<hd_tir::wire::Locations> {
        hd_tir::wire::read_locations(&self.bytes, false)
    }
}

/// The methods that a module's derivations add, and the body of each.
#[derive(Default)]
pub struct Methods {
    pub items: Vec<Item>,
    pub bodies: Vec<Written>,
}

/// What a module's derivations add to it (`selfhost/src/check/give.hd`,
/// `write_derived`).
#[derive(Debug)]
pub enum Derivations {
    /// Why this checker makes it all instead.
    Left(String),
    /// The methods, in the bytes of `hd_iface::encode_items`, and the wire
    /// form of the body of each. The bodies of the facts that they read are
    /// the module's of [`Part::Derived`].
    Made {
        items: Vec<u8>,
        bodies: Vec<Arc<Vec<u8>>>,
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
    /// `hd_iface::encode_items`.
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
    Checked { tir: Arc<Vec<u8>>, beside: Vec<u8> },
    /// The body has an error.
    Refused(Refusal),
    /// The form of the body that the checker does not support.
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

    /// The linter's facts of the module.
    #[must_use]
    pub fn noted(&self) -> Option<&SourceFacts> {
        self.head.noted.as_ref()
    }

    /// [`Heading::told`].
    #[must_use]
    pub fn told(&self) -> Option<&[u8]> {
        self.head.told.as_deref()
    }

    /// What the check of its host capability traits gives beside its own
    /// errors.
    #[must_use]
    pub fn hosts(&self) -> &Hosts {
        &self.head.hosts
    }

    /// Keeps how a body ended; `false` when the stage gave another for
    /// `key`. Of the bodies of one key that it declined, as those of a name
    /// declared twice, the first stays.
    #[must_use]
    pub fn add(&mut self, key: Key, given: Given) -> bool {
        if let Some(first) = self.bodies.get(&key) {
            return matches!((first, &given), (Given::Declined(_), Given::Declined(_)));
        }
        self.order.push(key);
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

    /// Each form of the module that hd's checker does not support, and what it
    /// is of: a body, the module's declarations or a derivation.
    fn unsupported(&self, names: &Names<'_>, path: &str) -> Vec<(NodeIdx, String)> {
        let bodies = self.order.iter().filter_map(|key| match &self.bodies[key] {
            Given::Declined(why) => {
                let item = names.path(key.def).clone();
                hd_base::stage_log::left("check", || format!("{item} {:?}", key.part), why);
                // A derivation's node may be one of an earlier REPL input.
                let node = match key.part {
                    Part::Derived => NodeIdx::NONE,
                    _ => key.node,
                };
                Some((node, format!("{why}, in `{item}`")))
            }
            Given::Checked { .. } | Given::Refused(_) => None,
        });
        let derived = match &self.head.derived {
            Derivations::Left(why) => Some(why),
            Derivations::Made { .. } => None,
        };
        let whole = self.head.left.iter().chain(derived).map(|why| {
            hd_base::stage_log::left("check", || path.to_owned(), why);
            (NodeIdx::NONE, format!("{why}, in `{path}`"))
        });
        bodies.chain(whole).collect()
    }

    #[must_use]
    pub fn joint(&self) -> &Joint {
        &self.head.joint
    }

    #[must_use]
    pub fn summary(&self) -> &Summary {
        &self.head.summary
    }

    /// The module as the stage checked it. Its name is `path` and its text
    /// `src`. `verify` checks the invariants of each body. The errors are
    /// added to `diags`, whatever this returns.
    ///
    /// A refused body is one poison value. Cost: one look at each body's tables and tags, and
    /// at the function around each default where the module has a
    /// `@cfg` function.
    ///
    /// # Errors
    /// The module has no error and a form that the checker does not support, or
    /// a body or a record does not read, which is a bug of the stage.
    pub fn module(
        &self,
        names: &Names<'_>,
        (path, src): (&str, &Src<'_>),
        verify: bool,
        diags: &mut DiagBuf,
    ) -> StageResult<Whole> {
        let file = src.span(src.root()).file;
        report(file, &self.head.errors, diags);
        // The order in which this checker gave them, which each part's own
        // order keeps.
        let rank = |key: &Key| match key.part {
            Part::Init => Some(0),
            Part::Function if key.node != NodeIdx::NONE => Some(1),
            Part::ErrorMessage | Part::ErrorCause | Part::ErrorFrom => Some(2),
            Part::Function => Some(3),
            // Those that a module's cases name follow them.
            Part::TestCase => Some(4),
            Part::Default => Some(5),
            Part::Facts => Some(6),
            Part::Derived => Some(7),
            // Only their errors are asked for.
            Part::DeclarationFacts | Part::AnnotateCheck => None,
        };
        let mut keys = Vec::with_capacity(self.order.len());
        for key in &self.order {
            if let Given::Refused(refusal) = &self.bodies[key] {
                report(file, &refusal.rows, diags);
                // The declaration that they are of has their error.
                if key.part == Part::Derived {
                    continue;
                }
            }
            keys.extend(rank(key).map(|at| (at, *key)));
        }
        if let Some(cases) = &self.head.cases {
            report(file, &cases.errors, diags);
        }
        // One in a module with an error may owe it to that.
        let unsupported = self.unsupported(names, path);
        if !diags.has_errors()
            && let Some((node, what)) = unsupported.into_iter().next()
        {
            let span = src.span(match node {
                NodeIdx::NONE => src.root(),
                node => src.parse.tree.node(node),
            });
            return Err(NotImplemented::new(Stage::Body, what).at(span));
        }
        keys.sort_stable_by_key(|(at, _)| *at);
        let tree = &src.parse.tree;
        let profile = |key: &Key| cfg_profile(src, tree.node(key.node));
        let configured: Vec<(NodeIdx, BuildProfile)> = (keys.iter())
            .filter(|(at, _)| *at == 1)
            .filter_map(|(_, key)| Some((key.node, profile(key)?)))
            .collect();
        let mut out = Whole::default();
        for (_, key) in &keys {
            let body = match &self.bodies[key] {
                Given::Checked { tir, .. } => {
                    // Its bytes say a default's kind.
                    let fact = matches!(key.part, Part::Facts | Part::Derived);
                    let kind = fact.then_some(BodyKind::Fact);
                    Written::new(names, key.def, tir, kind, verify)?
                }
                Given::Refused(_) | Given::Declined(_) => refused(names, *key, verify)?,
            };
            let of = match key.part {
                Part::Function | Part::Facts if !configured.is_empty() => {
                    configured.iter().find(|(node, _)| *node == key.node)
                }
                // One of a parameter is its function's.
                Part::Default if !configured.is_empty() => {
                    let around = std::iter::successors(Some(key.node), |n| tree.parent(*n))
                        .find(|n| tree.node(*n).kind() == SyntaxKind::FnDecl);
                    configured.iter().find(|(node, _)| Some(*node) == around)
                }
                _ => None,
            };
            if let Some((_, profile)) = of {
                out.configured.push((out.bodies.len(), *profile));
            }
            out.bodies.push(body);
        }
        if let Derivations::Made { items, bodies } = &self.head.derived {
            out.derived = made(names, path, items, bodies)?;
        }
        if let Some(cases) = &self.head.cases {
            out.regs = (cases.found.iter()).map(|(case, _)| case.clone()).collect();
            (out.cases, _) = hd_iface::decode_items(names, &cases.items)
                .ok_or_else(|| torn(path, "the functions of its test cases do not read"))?;
        }
        Ok(out)
    }
}

/// Reports `rows`, each an error, in `file`.
fn report(file: FileId, rows: &[Row], diags: &mut DiagBuf) {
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

/// A stage's stop on `def`: `why`.
fn bug(names: &Names<'_>, def: DefId, why: &str) -> NotImplemented {
    let path = names.path(def);
    NotImplemented::bug(
        Stage::Body,
        format!("the ported `check` stage failed on `{path}`: {why}"),
    )
}

/// The methods `items` that a module's derivations add, with their bodies.
/// Cost: as [`Written::new`].
fn made(
    names: &Names<'_>,
    of: &str,
    items: &[u8],
    bodies: &[Arc<Vec<u8>>],
) -> StageResult<Methods> {
    let (items, _) = hd_iface::decode_items(names, items)
        .ok_or_else(|| torn(of, "the methods of its derivations do not read"))?;
    if items.len() != bodies.len() {
        return Err(torn(of, "a method of its derivations has no body"));
    }
    let bodies = (items.iter().zip(bodies))
        .map(|(item, tir)| Written::new(names, item.def, tir, None, false))
        .collect::<StageResult<_>>()?;
    Ok(Methods { items, bodies })
}

/// What is wrong with what the stage gave of the module `of`.
fn torn(of: &str, what: &str) -> NotImplemented {
    let what = format!("the ported `check` stage failed on {of}: {what}");
    NotImplemented::bug(Stage::Body, what)
}

/// What stands for the body of `key`, whose errors are reported: one poison
/// value.
fn refused(names: &Names<'_>, key: Key, verify: bool) -> StageResult<Written> {
    let kind = match key.part {
        Part::Default
        | Part::Facts
        | Part::Derived
        | Part::DeclarationFacts
        | Part::AnnotateCheck => BodyKind::Default,
        Part::Init => BodyKind::Init,
        Part::TestCase => BodyKind::TestCase,
        Part::Function | Part::ErrorMessage | Part::ErrorCause | Part::ErrorFrom => BodyKind::Fn,
    };
    let mut b = TirBuilder::new(key.def, kind).with_verification(verify);
    let blk = b.open_block();
    let p = b.emit(Tag::Poison, NONE, NONE, Ty::POISON, key.node);
    let root = b.close_block(blk, Some(p), Ty::POISON, key.node);
    let body =
        (b.finish(root, &[])).map_err(|e| VerifyError::bug(Stage::Body, "TIR verifier", &e))?;
    let bytes = hd_tir::wire::write_body(&body, names.pool, names.paths, names.syms)?;
    Written::new(names, key.def, &Arc::new(bytes), None, false)
}
