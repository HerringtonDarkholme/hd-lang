//! What a build is, as the data that `selfhost/src/cases/build.hd` reads: its
//! diagnostics, functions and layouts, its printed code, and its bodies.
//!
//! cost: [`module`] prints the module's code once.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use hd_base::wire::Reader;
use hd_driver::diagnostics::Diag;
use hd_driver::{FunctionOrigins, Output, StaticData};
use serde::{Deserialize, Serialize};

use super::builds::STD_CASE;
use super::builds::{self, Goal};
use super::{Build, Program, node_host, spans};

/// A build, but for its code and its bodies.
#[derive(Serialize)]
struct Built<'a> {
    reports: Vec<Report<'a>>,
    texts: Vec<(&'a str, &'a str)>,
    notes: &'a [String],
    module: bool,
    functions: Vec<Function<'a>>,
    layouts: Vec<Layout<'a>>,
    tests: Vec<Test<'a>>,
}

#[derive(Serialize)]
struct Report<'a> {
    severity: &'a str,
    code: Option<&'a str>,
    message: &'a str,
    at: At<'a>,
    span: Span<'a>,
    labels: Vec<Label<'a>>,
    fixes: Vec<Fix<'a>>,
}

#[derive(Serialize)]
struct Label<'a> {
    message: &'a str,
    at: At<'a>,
    span: Span<'a>,
}

#[derive(Serialize)]
struct Fix<'a> {
    title: &'a str,
    exact: bool,
    edits: Vec<Edit<'a>>,
}

#[derive(Serialize)]
struct Edit<'a> {
    span: Span<'a>,
    text: &'a str,
}

#[derive(Serialize)]
struct At<'a> {
    file: Option<&'a str>,
    line: Option<usize>,
    column: Option<usize>,
}

#[derive(Serialize)]
struct Span<'a> {
    file: &'a str,
    lo: u32,
    hi: u32,
}

#[derive(Serialize)]
struct Function<'a> {
    index: u32,
    name: &'a str,
    item: Option<&'a str>,
    type_args: &'a [String],
}

#[derive(Serialize)]
struct Layout<'a> {
    item: &'a str,
    name: &'a str,
    cycle_capable: bool,
    place: Place<'a>,
    fields: Vec<Field<'a>>,
}

#[derive(Serialize)]
struct Field<'a> {
    path: &'a str,
    ty: &'a str,
    offset: u32,
    place: Place<'a>,
}

#[derive(Serialize)]
struct Place<'a> {
    size: u32,
    align: u32,
    counted: &'a [(u32, bool)],
    niche: Option<Niche>,
}

#[derive(Serialize)]
struct Niche {
    offset: u32,
    bytes: u8,
    start: u64,
    end: u64,
}

#[derive(Serialize)]
struct Test<'a> {
    kind: &'a str,
    name: &'a str,
    file: &'a str,
    line: u32,
    ignore: Option<&'a str>,
    expect_panic: Option<&'a str>,
    run: Option<(u32, u32)>,
}

/// What a program did.
#[derive(Serialize)]
enum Ran {
    Ended {
        exit: u8,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    Overran,
    Failed {
        why: String,
    },
}

/// A function whose body a view asks for.
#[derive(Deserialize)]
pub(super) struct Asked {
    /// Its place in `Built::functions`.
    place: usize,
    /// Where `Output::own_text` may have its body, the best first.
    bodies: Vec<String>,
}

#[derive(Serialize)]
struct Module<'a> {
    lines: Vec<&'a str>,
    heads: Vec<(u32, &'a str)>,
    codes: Vec<Code<'a>>,
}

#[derive(Serialize)]
struct Code<'a> {
    own_locals: &'a str,
    instructions: Vec<(&'a str, Option<Bytes>)>,
    locals: &'a [Option<String>],
    statics: Vec<(u32, Static<'a>)>,
    globals: &'a [(u32, String)],
    counts: Vec<Count<'a>>,
    own: &'a str,
}

/// A range of the case's text.
type Bytes = (usize, usize);

#[derive(Serialize)]
enum Static<'a> {
    Bytes { bytes: &'a [u8] },
    Named { name: &'a str },
    Vtable { slots: &'a [u32] },
}

#[derive(Serialize)]
struct Count<'a> {
    action: &'a str,
    subject: &'a str,
    reason: String,
    span: Option<Bytes>,
}

#[derive(Serialize)]
struct Body<'a> {
    path: &'a str,
    text: &'a str,
    spans: Vec<Option<Bytes>>,
}

/// What `p` built as `at` for `goal` is, as JSON.
pub(super) fn built(goal: Goal, p: &Program, at: Build) -> Vec<u8> {
    let built = builds::build(goal, p, at);
    json(&Built {
        reports: reports(&built),
        texts: texts(&built),
        notes: &built.fixture_notes,
        module: built.wasm.is_some(),
        functions: built.instruction_origins.iter().map(function).collect(),
        layouts: built.fixture_layouts.iter().map(layout).collect(),
        tests: built.tests.iter().map(test).collect(),
    })
}

fn reports(built: &Output) -> Vec<Report<'_>> {
    let reports = built.diags.rows().zip(&built.reports);
    reports
        .map(|(row, report)| Report {
            severity: report.severity_word(),
            code: report.code.as_ref().map(hd_base::diag::Code::as_str),
            message: &report.message,
            at: At {
                file: report.file.as_deref(),
                line: report.line,
                column: report.column,
            },
            span: span(built, row.primary),
            labels: (row.labels.iter().zip(more(report).1))
                .map(|((span_of, _), (message, at))| Label {
                    message,
                    at,
                    span: span(built, *span_of),
                })
                .collect(),
            fixes: (row.fixes.iter().zip(more(report).0))
                .map(|(edits, (title, exact))| Fix {
                    title,
                    exact,
                    edits: (edits.iter())
                        .map(|(at, text)| Edit {
                            span: span(built, *at),
                            text,
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect()
}

type Titles<'a> = Vec<(&'a str, bool)>;
type Places<'a> = Vec<(&'a str, At<'a>)>;

/// The title of each fix of `report` and whether it is exact, and each label
/// and where it is (`selfhost/src/diag/record.hd`).
fn more(report: &Diag) -> (Titles<'_>, Places<'_>) {
    if report.more.is_empty() {
        return Default::default();
    }
    let mut r = Reader::new(&report.more);
    let fixes = (0..r.count()).map(|_| {
        let fix = (r.str(), r.u8() != 0);
        for _ in 0..r.count() {
            let _ = (r.str(), r.u32(), r.u32(), r.str());
        }
        fix
    });
    let fixes = fixes.collect();
    let number = |r: &mut Reader<'_>| {
        let n = (r.u8() != 0).then(|| r.u64())?;
        usize::try_from(n).ok()
    };
    let labels = (0..r.count()).map(|_| {
        let message = r.str();
        let file = (r.u8() != 0).then(|| r.str());
        let (line, column) = (number(&mut r), number(&mut r));
        let _ = (number(&mut r), number(&mut r));
        (message, At { file, line, column })
    });
    let labels = labels.collect();
    assert!(r.ok() && r.at_end(), "the end of a report reads");
    (fixes, labels)
}

/// Each file that a diagnostic or an edit is in.
fn texts(built: &Output) -> Vec<(&str, &str)> {
    let spans = built.diags.rows().flat_map(|row| {
        let edits = row.fixes.into_iter().flatten().map(|(at, _)| at);
        edits.chain([row.primary])
    });
    let files = spans.filter_map(|s| s.file.get().map(|_| s.file.idx()));
    let files: BTreeSet<usize> = files.collect();
    let text = |f: usize| Some((&built.files.get(f)?[..], &built.texts.get(f)?[..]));
    files.into_iter().filter_map(text).collect()
}

fn test(case: &hd_driver::TestCase) -> Test<'_> {
    Test {
        kind: &case.kind,
        name: &case.name,
        file: &case.file,
        line: case.line,
        ignore: case.ignore.as_deref(),
        expect_panic: case.expect_panic.as_deref(),
        run: case.run,
    }
}

fn span(built: &Output, at: hd_base::Span) -> Span<'_> {
    let file = at.file.get().and_then(|_| built.files.get(at.file.idx()));
    Span {
        file: file.map_or("", String::as_str),
        lo: at.lo,
        hi: at.hi,
    }
}

fn function(f: &FunctionOrigins) -> Function<'_> {
    Function {
        index: f.index,
        name: &f.name,
        item: f.item.as_deref(),
        type_args: &f.type_args,
    }
}

fn layout(of: &hd_driver::FixtureLayout) -> Layout<'_> {
    Layout {
        item: &of.item,
        name: &of.layout.name,
        cycle_capable: of.layout.cycle_capable,
        place: place(&of.layout.at),
        fields: (of.layout.fields.iter())
            .map(|f| Field {
                path: &f.path,
                ty: &f.ty,
                offset: f.offset,
                place: place(&f.at),
            })
            .collect(),
    }
}

fn place(of: &hd_driver::Place) -> Place<'_> {
    Place {
        size: of.size,
        align: of.align,
        counted: &of.counted,
        niche: of.niche.map(|n| Niche {
            offset: n.offset,
            bytes: n.bytes,
            start: n.start,
            end: n.end,
        }),
    }
}

/// The code of `p` built as `at`, with that of the functions `asked`, as JSON.
///
/// # Panics
/// The build has no module.
pub(super) fn module(p: &Program, at: Build, asked: &[Asked]) -> Vec<u8> {
    let built = builds::build(Goal::Emit, p, at);
    let printed = Printed::of(built.wasm.as_deref().expect("a build with a module"));
    let spans = case_spans(p, at, &built);
    let code = |one: &Asked| {
        let f = &built.instruction_origins[one.place];
        let start = printed.bodies[&f.index];
        let from = |origin: Option<u32>| spans.span(f.item.as_deref()?, origin?);
        let instructions = f.instructions.iter().map(|i| {
            let line = printed.lines.get(&(start + u64::from(i.offset)));
            (line.map_or("", String::as_str), from(i.origin))
        });
        let counts = f.counts.iter().map(|c| Count {
            action: c.action.name(),
            subject: &c.subject,
            reason: c.reason.to_string(),
            span: from(c.origin),
        });
        let own = one.bodies.iter().find_map(|b| built.own_text.get(b));
        Code {
            own_locals: printed.own_locals(start),
            instructions: instructions.collect(),
            locals: &f.locals,
            statics: f.statics.iter().map(|(at, d)| (*at, data(d))).collect(),
            globals: &f.globals,
            counts: counts.collect(),
            own: own.map_or("", |own| &own.text),
        }
    };
    json(&Module {
        lines: printed.head(),
        heads: printed.heads(),
        codes: asked.iter().map(code).collect(),
    })
}

/// The bodies of the case's package in `p` built as `at` for `goal`, as JSON.
pub(super) fn bodies(goal: Goal, p: &Program, at: Build) -> Vec<u8> {
    let built = builds::build(goal, p, at);
    let spans = case_spans(p, at, &built);
    let owned = built.own_text.iter().map(|(path, own)| Body {
        path,
        text: &own.text,
        spans: own.syn.iter().map(|n| spans.node_span(path, *n)).collect(),
    });
    let checked = built.tir_text.iter().map(|(path, text)| Body {
        path,
        text,
        spans: spans.body(path),
    });
    json(&match goal {
        Goal::Emit => owned.collect::<Vec<_>>(),
        _ => checked.collect(),
    })
}

/// How long the program of a case may run on the shared host. A stage program
/// runs in milliseconds; one that overruns fails alone.
const LIMIT: Duration = Duration::from_mins(1);

/// What the program of `p` built as `at` for `goal` does on the shared Node
/// host, or its test cases `chosen` ([`node_host::run_tests`]), as JSON.
///
/// # Panics
/// The build has no module.
pub(super) fn ran(goal: Goal, p: &Program, at: Build, chosen: Option<&str>) -> Vec<u8> {
    let built = builds::build(goal, p, at);
    let wasm = built.wasm.as_deref().expect("a build with a module");
    let ran = match chosen {
        Some(tests) => node_host::run_tests(wasm, tests, LIMIT),
        None => node_host::run(wasm, &[], LIMIT),
    };
    json(&match ran {
        Ok(ran) => Ran::Ended {
            exit: ran.exit,
            stdout: ran.stdout,
            stderr: ran.stderr,
        },
        Err(why) if why.starts_with(node_host::TIMED_OUT) => Ran::Overran,
        Err(why) => Ran::Failed { why },
    })
}

/// Where the bodies of the file with the case's own text come from.
fn case_spans(p: &Program, at: Build, built: &Output) -> spans::Spans {
    spans::Spans::of(built, if at.std { STD_CASE } else { &p.main })
}

fn data(data: &StaticData) -> Static<'_> {
    match data {
        StaticData::Bytes(bytes) => Static::Bytes { bytes },
        StaticData::Named(name) => Static::Named { name },
        StaticData::VTable(slots) => Static::Vtable { slots },
    }
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("text and numbers are JSON")
}

/// The printed lines of a module by the bytes that they print.
struct Printed {
    lines: BTreeMap<u64, String>,
    /// Where each body starts, by its function's index.
    bodies: BTreeMap<u32, u64>,
}

impl Printed {
    fn of(wasm: &[u8]) -> Self {
        let mut storage = String::new();
        let lines: BTreeMap<u64, String> = wasmprinter::Config::new()
            .offsets_and_lines(to_data(wasm), &mut storage)
            .expect("the module prints")
            .filter_map(|(at, line)| Some((at?, line.trim().to_owned())))
            .collect();
        let bodies = lines
            .iter()
            .filter_map(|(at, line)| {
                let (index, _) = line.strip_prefix("(func (;")?.split_once(";)")?;
                Some((index.parse().ok()?, *at))
            })
            .collect();
        Self { lines, bodies }
    }

    fn head(&self) -> Vec<&str> {
        let end = self.bodies.values().min().copied().unwrap_or(u64::MAX);
        self.lines.range(..end).map(|(_, l)| l.as_str()).collect()
    }

    /// The first line of each body, by its function's index.
    fn heads(&self) -> Vec<(u32, &str)> {
        let heads = self.bodies.iter();
        heads.map(|(k, at)| (*k, &*self.lines[at])).collect()
    }

    /// The line of the locals of the body at `start`, past its parameters.
    fn own_locals(&self, start: u64) -> &str {
        let next = self.lines.range(start + 1..).next();
        next.map(|(_, l)| l.as_str())
            .filter(|l| l.starts_with("(local "))
            .unwrap_or("")
    }
}

/// `wasm` up to the end of its code and data sections. The names come after
/// them, and a module without names prints each function, local and type by its
/// number.
fn to_data(wasm: &[u8]) -> &[u8] {
    let (mut at, mut end) = (8, wasm.len());
    while at < wasm.len() {
        let kept = matches!(wasm[at], 10 | 11);
        at += 1;
        let size = hd_base::leb::get(wasm, &mut at, 32).expect("a section's size");
        at += usize::try_from(size).expect("a section in memory");
        if kept {
            end = at;
        }
    }
    &wasm[..end]
}
