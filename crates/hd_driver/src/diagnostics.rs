//! Diagnostics as the CLI and the playground report them: one record per
//! diagnostic, whatever found it (a manifest rule, the command line, or the
//! compiler). The CLI's words for one, as text or as a JSON line, are
//! `selfhost/src/diag/render.hd`'s, which reads the bytes of [`encode`].
//! Messages name test and task code by file
//! (`module.test.integration.no-path`, `cli.task.no-path`).

use hd_base::diag::{Code, DiagBuf, Severity};
use hd_base::wire::Writer;
use hd_base::{FileId, NotImplemented, Span, Stage};

/// One diagnostic. A command-line error has no code; a diagnostic that no
/// source text causes has no file (`cli.json.diagnostic.no-position`).
/// Lines and columns are 1-based; a column counts characters. The end is
/// where the primary span stops, for an editor to underline; the CLI's
/// text and JSON lines leave it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    pub code: Option<Code>,
    pub severity: Severity,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub end_line: Option<usize>,
    pub end_column: Option<usize>,
    /// Its fixes and labels, as `selfhost/src/diag/record.hd` writes and
    /// reads them. Empty for one that has none.
    pub more: Vec<u8>,
}

impl Diag {
    #[must_use]
    pub fn error(code: Option<Code>, message: &str) -> Diag {
        Diag::new(code, Severity::Error, message)
    }

    #[must_use]
    pub fn new(code: Option<Code>, severity: Severity, message: &str) -> Diag {
        Diag {
            code,
            severity,
            message: message.to_owned(),
            file: None,
            line: None,
            column: None,
            end_line: None,
            end_column: None,
            more: Vec::new(),
        }
    }

    /// The same diagnostic at `file`, and at `line` when it has one.
    #[must_use]
    pub fn at(mut self, file: &str, line: Option<usize>) -> Diag {
        self.file = Some(file.to_owned());
        self.line = line;
        self.column = line.map(|_| 1);
        self
    }

    #[must_use]
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    #[must_use]
    pub fn severity_word(&self) -> &'static str {
        match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// What a REPL input shows of its build's diagnostics: every error, since
/// any error stops the input, but only the warnings located in the input
/// itself (`file`, such as `repl#3`). An earlier input's or the package's
/// warnings were shown when that code was built.
#[must_use]
pub fn for_input(diags: Vec<Diag>, file: &str) -> Vec<Diag> {
    diags
        .into_iter()
        .filter(|d| d.is_error() || d.file.as_deref() == Some(file))
        .collect()
}

/// The files that a run's diagnostics point into, and how the user reads the
/// names in their texts.
pub struct Files<'a> {
    pub names: &'a [String],
    /// Per file, its module's path.
    pub modules: &'a [String],
    /// `ModuleTable::shown_roots`.
    pub roots: &'a [hd_project::ShownRoot],
    /// The text of a file, by place, asked for once a diagnostic names it.
    pub text: &'a dyn Fn(usize) -> std::sync::Arc<str>,
}

impl Files<'_> {
    /// Puts `diags` in content order without exact repeats, and gives the
    /// report of each (`selfhost/src/diag/settled.hd`). When the stage fails,
    /// that is one more error, and no report has a place. Cost: one job, none
    /// for no diagnostics.
    #[must_use]
    pub fn settle(&self, diags: &mut DiagBuf) -> Vec<Diag> {
        if diags.is_empty() {
            return Vec::new();
        }
        let answer = hd_base::syntax::reports(&self.job(diags), &mut |ask| {
            let file = std::str::from_utf8(ask).ok();
            let file = file.and_then(|ask| ask.strip_prefix("text ")?.parse().ok());
            file.map_or_else(Vec::new, |file| (self.text)(file).as_bytes().to_vec())
        });
        let settled = answer.and_then(|answer| {
            let mut r = hd_base::wire::Reader::new(&answer);
            let order: Vec<usize> = (0..r.count()).map(|_| r.u32() as usize).collect();
            let reports = decode(r.rest()).filter(|reports| reports.len() == order.len());
            let reports = reports.ok_or("the reports of a run do not read")?;
            Ok((order, reports))
        });
        match settled {
            Ok((order, reports)) => {
                *diags = diags.chosen(&order);
                reports
            }
            Err(why) => {
                diags.internal_error(crate::modules::NOWHERE, &why);
                (diags.rows())
                    .map(|row| Diag::new(Some(Code::named(row.code)), row.severity, row.message))
                    .collect()
            }
        }
    }

    /// `diags` as the job reads them (`selfhost/src/diag/rows.hd`).
    fn job(&self, diags: &DiagBuf) -> Vec<u8> {
        let mut w = Writer::default();
        for names in [self.names, self.modules] {
            w.len_of(names);
            for name in names {
                w.str(name);
            }
        }
        w.len_of(self.roots);
        for root in self.roots {
            w.str(&root.root);
            w.str(&root.ident);
            w.u8(u8::from(root.key.is_some()));
            if let Some(key) = &root.key {
                w.str(key);
            }
        }
        diags.write(&mut w);
        w.bytes
    }
}

/// Reports a stage's stop at the construct, or at the sentinel span when
/// the stage has no position: a construct this build does not support, as
/// an `unsupported` error, or a failed internal check
/// ([`NotImplemented::bug`]), as an internal error that asks for a report.
pub(crate) fn report_stop(diags: &mut DiagBuf, s: Stage, e: &NotImplemented) {
    let span = e.span.unwrap_or(Span {
        file: FileId::from_raw(u32::MAX),
        lo: 0,
        hi: 0,
    });
    let (name, what) = (s.name(), &e.what);
    if e.bug {
        diags.internal_error(
            span,
            &format!("the compiler hit a bug in stage {name} ({what}); please report it"),
        );
    } else if let Some(limit) = e.limit {
        let code = match limit {
            hd_base::Limit::ValueSize => Code::TYPE_TOO_LARGE,
            hd_base::Limit::LaneCount => Code::SIMD_LANE_COUNT,
            hd_base::Limit::BitcastSize => Code::SIMD_BITCAST_SIZE,
        };
        let why = "the above error was encountered while instantiating this code";
        let beside: Vec<(Span, &str)> = e.layout_span.iter().map(|at| (*at, why)).collect();
        diags.error_beside(&code, span, what, &beside);
    } else {
        diags.error(
            &Code::UNSUPPORTED,
            span,
            &format!("stage {name}: {what} is not supported"),
        );
    }
}

pub use hd_base::diag::quote;

/// `diags` as bytes that [`decode`] reads back equal, for a caller that
/// stores a report under a [`crate::CachePlace`].
#[must_use]
pub fn encode(diags: &[Diag]) -> Vec<u8> {
    let opt = |w: &mut Writer, v: Option<usize>| match v {
        None => w.u8(0),
        Some(v) => {
            w.u8(1);
            w.u64(v as u64);
        }
    };
    let mut w = Writer::default();
    w.len_of(diags);
    for d in diags {
        w.str(d.code.as_ref().map_or("", Code::as_str));
        w.u8(u8::from(d.severity == Severity::Warning));
        w.str(&d.message);
        match &d.file {
            None => w.u8(0),
            Some(f) => {
                w.u8(1);
                w.str(f);
            }
        }
        for v in [d.line, d.column, d.end_line, d.end_column] {
            opt(&mut w, v);
        }
        w.blob(&d.more);
    }
    w.bytes
}

/// The diagnostics [`encode`] wrote, or `None` for damaged bytes.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Vec<Diag>> {
    use hd_base::wire::Reader;
    let opt = |r: &mut Reader<'_>| match r.u8() {
        0 => None,
        _ => usize::try_from(r.u64()).ok(),
    };
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let code = match r.str() {
            "" => None,
            name => Some(Code::named(name)),
        };
        let severity = if r.u8() == 0 {
            Severity::Error
        } else {
            Severity::Warning
        };
        let message = r.str().to_owned();
        let file = (r.u8() != 0).then(|| r.str().to_owned());
        let (line, column, end_line, end_column) =
            (opt(&mut r), opt(&mut r), opt(&mut r), opt(&mut r));
        out.push(Diag {
            code,
            severity,
            message,
            file,
            line,
            column,
            end_line,
            end_column,
            more: r.blob().to_vec(),
        });
    }
    (r.ok() && r.at_end()).then_some(out)
}
