//! The root `KNOWN_FAILURES.tsv`: the conformance cases the Rust compiler
//! may fail, for the CLI tier (`hd_command/tests/cli_conformance.rs`): each
//! of its cases must pass unless a row lists it, and a listed case that
//! passes is an error too, so the list stays exact. The driver tier has the
//! same rule in hd (`selfhost/src/known_failures.hd`).
//!
//! The file is tab-separated with the columns `path`, `issue`, `engine`,
//! `reason`.
//! `path` is the case path from `spec/conformance/cases.tsv`, or `cli/NAME`
//! for a CLI case. `issue` is the GitHub issue `#N` that tracks the fix.
//! `engine` is empty for every engine, or one engine name (`node`,
//! `wasmtime`). An optional `@` suffix selects builds by `+`-joined traits,
//! each of which the build must have: a pipeline, `dev` or `optimized`, and
//! `checked`, the checked runtime. So `@optimized` without an engine
//! selects both engines' optimized builds, checked or not, and
//! `node@optimized+checked` only Node's checked optimized ones. `reason`
//! explains the failure.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

/// The header line of `KNOWN_FAILURES.tsv`.
pub const HEADER: &str = "path\tissue\tengine\treason";

/// The engines a row may name.
pub const ENGINES: [&str; 2] = ["node", "wasmtime"];

/// The build traits a row's `@` suffix may name.
const TRAITS: [&str; 3] = ["dev", "optimized", "checked"];

/// The builds of one tier's run: the pipeline of every build, when the
/// tier fixes one, and whether they link the checked runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Build<'a> {
    pub pipeline: Option<&'a str>,
    pub checked: bool,
}

impl Build<'_> {
    /// Whether these builds have build trait `name`.
    fn has(self, name: &str) -> bool {
        if name == "checked" {
            self.checked
        } else {
            self.pipeline == Some(name)
        }
    }
}

/// One row of `KNOWN_FAILURES.tsv`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownFailure {
    pub path: String,
    pub issue: String,
    /// `None` for every engine.
    pub engine: Option<String>,
    pub reason: String,
}

impl KnownFailure {
    /// Whether the row applies to a run on `engine`.
    #[must_use]
    pub fn applies_to(&self, engine: &str) -> bool {
        self.engine.as_deref().is_none_or(|own| {
            let own = own.split('@').next().unwrap_or_default();
            own.is_empty() || own == engine
        })
    }

    /// Match a build-qualified row without accepting it in other builds:
    /// `build` has every trait the row names.
    #[must_use]
    pub fn applies_in(&self, engine: &str, build: Build<'_>) -> bool {
        self.applies_to(engine)
            && self
                .engine
                .as_deref()
                .and_then(|own| own.split_once('@'))
                .is_none_or(|(_, traits)| traits.split('+').all(|name| build.has(name)))
    }
}

/// Parses the text of `KNOWN_FAILURES.tsv`.
///
/// # Errors
/// On a wrong header, a row without four columns, an issue that is not
/// `#N`, an unknown engine, an empty path or reason, or a repeated path
/// and engine.
pub fn parse(text: &str) -> Result<Vec<KnownFailure>, String> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(format!(
            "KNOWN_FAILURES.tsv must start with the header `{HEADER}`"
        ));
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [path, issue, engine, reason] = fields[..] else {
            return Err(format!("KNOWN_FAILURES.tsv row needs four columns: {line}"));
        };
        let number = issue.strip_prefix('#').unwrap_or_default();
        if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("KNOWN_FAILURES.tsv issue must be #N: {line}"));
        }
        let (name, traits) = engine
            .split_once('@')
            .map_or((engine, None), |(e, t)| (e, Some(t)));
        let traits: Vec<&str> = traits.map_or_default(|t| t.split('+').collect());
        let unique: BTreeSet<&str> = traits.iter().copied().collect();
        if (!name.is_empty() && !ENGINES.contains(&name))
            || traits.iter().any(|t| !TRAITS.contains(t))
            || unique.len() != traits.len()
            || (unique.contains("dev") && unique.contains("optimized"))
        {
            return Err(format!(
                "KNOWN_FAILURES.tsv engine must be empty or one of {ENGINES:?}, optionally @ and `+`-joined build traits of {TRAITS:?}, one pipeline at most: {line}"
            ));
        }
        if path.is_empty() || reason.is_empty() {
            return Err(format!(
                "KNOWN_FAILURES.tsv row needs a path and a reason: {line}"
            ));
        }
        if !seen.insert((path, engine)) {
            return Err(format!("KNOWN_FAILURES.tsv repeats a row: {line}"));
        }
        rows.push(KnownFailure {
            path: path.to_owned(),
            issue: issue.to_owned(),
            engine: (!engine.is_empty()).then(|| engine.to_owned()),
            reason: reason.to_owned(),
        });
    }
    Ok(rows)
}

/// Reads and parses `KNOWN_FAILURES.tsv` at the repository root.
///
/// # Panics
/// If the file cannot be read or does not parse.
#[must_use]
pub fn load(root: &Path) -> Vec<KnownFailure> {
    let text =
        std::fs::read_to_string(root.join("KNOWN_FAILURES.tsv")).expect("KNOWN_FAILURES.tsv");
    parse(&text).unwrap_or_else(|error| panic!("{error}"))
}

/// One case's result: its path and, unless it passed, its bucket (the
/// failure or unsupported reason).
pub struct Outcome<'a> {
    pub path: &'a str,
    pub bucket: Option<String>,
}

/// Applies the rule to one tier's full run on `engine`. `build` names the
/// optimization pipeline of every build when the tier fixes one, and
/// whether they are checked, for the rows and the summary line. `in_tier` picks the rows that belong to the tier. Returns the summary to print and the
/// errors: a case that does not pass and has no row, a listed case that
/// passes, and a row that names no case of the tier.
#[must_use]
pub fn judge(
    tier: &str,
    engine: &str,
    build: Build<'_>,
    known: &[KnownFailure],
    in_tier: impl Fn(&str) -> bool,
    outcomes: &[Outcome<'_>],
) -> (String, Vec<String>) {
    let listed: BTreeMap<&str, &KnownFailure> = known
        .iter()
        .filter(|row| in_tier(&row.path) && row.applies_in(engine, build))
        .map(|row| (row.path.as_str(), row))
        .collect();
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    let (mut pass, mut known_count, mut fail, mut unsupported) = (0, 0, 0, 0);
    let mut buckets: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for outcome in outcomes {
        let row = listed.get(outcome.path);
        if row.is_some() {
            seen.insert(outcome.path);
        }
        match (&outcome.bucket, row) {
            (None, None) => pass += 1,
            (None, Some(_)) => {
                pass += 1;
                errors.push(format!(
                    "{} passes now: remove its row from KNOWN_FAILURES.tsv",
                    outcome.path
                ));
            }
            (Some(bucket), row) => {
                let mut entry = outcome.path.to_owned();
                if let Some(row) = row {
                    known_count += 1;
                    write!(entry, " (known, {})", row.issue).expect("write summary");
                } else {
                    if bucket.starts_with("unsupported") {
                        unsupported += 1;
                    } else {
                        fail += 1;
                    }
                    errors.push(format!(
                        "{}: {bucket}: fix it or list it in KNOWN_FAILURES.tsv with its issue",
                        outcome.path
                    ));
                }
                buckets.entry(bucket).or_default().push(entry);
            }
        }
    }
    for path in listed.keys() {
        if !seen.contains(path) {
            errors.push(format!(
                "{path}: no such {tier} case: remove its row from KNOWN_FAILURES.tsv"
            ));
        }
    }
    let mut on = build.pipeline.map_or_else(
        || engine.to_owned(),
        |pipeline| format!("{engine}, {pipeline} pipeline"),
    );
    if build.checked {
        on.push_str(", checked");
    }
    let mut summary = format!(
        "\n{tier} conformance on {on}: pass {pass}, known {known_count}, fail {fail}, unsupported {unsupported}, total {}\n",
        outcomes.len()
    );
    for (bucket, paths) in buckets {
        writeln!(summary, "  {bucket} ({}):", paths.len()).expect("write summary");
        for path in paths {
            writeln!(summary, "    {path}").expect("write summary");
        }
    }
    (summary, errors)
}

/// Judges only the cases that a filtered run selected. Known rows outside
/// that selection are not missing cases; selected rows keep the full run's
/// exception and unexpected-pass rules.
#[must_use]
pub fn judge_selection(
    tier: &str,
    engine: &str,
    build: Build<'_>,
    known: &[KnownFailure],
    outcomes: &[Outcome<'_>],
) -> (String, Vec<String>) {
    let selected: BTreeSet<&str> = outcomes.iter().map(|outcome| outcome.path).collect();
    judge(
        tier,
        engine,
        build,
        known,
        |path| selected.contains(path),
        outcomes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: Build<'static> = Build {
        pipeline: Some("dev"),
        checked: false,
    };
    const OPTIMIZED: Build<'static> = Build {
        pipeline: Some("optimized"),
        checked: false,
    };

    fn rows() -> Vec<KnownFailure> {
        parse("path\tissue\tengine\treason\na.hd\t#9\t\tunsupported\nb.hd\t#2\twasmtime\ttrap\n")
            .expect("parses")
    }

    #[test]
    fn rows_parse_and_bad_rows_are_refused() {
        let rows = rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].engine.as_deref(), Some("wasmtime"));
        assert!(rows[0].applies_to("node") && !rows[1].applies_to("node"));
        assert!(parse("path\texpected\n").is_err());
        assert!(parse(&format!("{HEADER}\na.hd\t9\t\twhy\n")).is_err());
        assert!(parse(&format!("{HEADER}\na.hd\t#9\tv8\twhy\n")).is_err());
        assert!(parse(&format!("{HEADER}\na.hd\t#9\t\t\n")).is_err());
        assert!(parse(&format!("{HEADER}\na.hd\t#9\t\twhy\na.hd\t#9\t\twhy\n")).is_err());
    }

    #[test]
    fn pipeline_pins_are_exact_and_cannot_hide_a_new_pass() {
        let rows = parse(&format!(
            "{HEADER}\na.hd\t#2199\t@optimized\tsplicer crash\n"
        ))
        .expect("pipeline pin parses");
        let pass = [Outcome {
            path: "a.hd",
            bucket: None,
        }];
        let crash = [Outcome {
            path: "a.hd",
            bucket: Some("crash:panic".to_owned()),
        }];
        assert!(
            judge("driver", "node", DEV, &rows, |_| true, &pass)
                .1
                .is_empty()
        );
        for engine in ENGINES {
            assert!(rows[0].applies_in(engine, OPTIMIZED));
            assert!(
                judge("driver", engine, OPTIMIZED, &rows, |_| true, &crash)
                    .1
                    .is_empty()
            );
            assert_eq!(
                judge("driver", engine, OPTIMIZED, &rows, |_| true, &pass)
                    .1
                    .len(),
                1
            );
        }
        assert_eq!(
            judge("driver", "node", DEV, &rows, |_| true, &crash)
                .1
                .len(),
            1
        );
        let scoped =
            parse(&format!("{HEADER}\na.hd\t#9\tnode@optimized\twhy\n")).expect("scoped pin");
        assert!(!scoped[0].applies_in("wasmtime", OPTIMIZED));
        assert!(parse(&format!("{HEADER}\na.hd\t#9\t@unknown\twhy\n")).is_err());
    }

    #[test]
    fn checked_pins_need_every_named_trait() {
        let rows = parse(&format!(
            "{HEADER}\na.hd\t#2508\tnode@checked\tleak\nb.hd\t#9\t@optimized+checked\twhy\n"
        ))
        .expect("checked pins parse");
        let checked = |pipeline| Build {
            pipeline: Some(pipeline),
            checked: true,
        };
        assert!(rows[0].applies_in("node", checked("dev")));
        assert!(rows[0].applies_in("node", checked("optimized")));
        assert!(!rows[0].applies_in("node", DEV));
        assert!(!rows[0].applies_in("wasmtime", checked("dev")));
        assert!(rows[1].applies_in("wasmtime", checked("optimized")));
        assert!(!rows[1].applies_in("node", checked("dev")));
        assert!(!rows[1].applies_in("node", OPTIMIZED));
        let leak = [Outcome {
            path: "a.hd",
            bucket: Some("fail:runtime-exit".to_owned()),
        }];
        let (summary, errors) = judge_selection("driver", "node", checked("dev"), &rows, &leak);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(summary.contains("on node, dev pipeline, checked: pass 0, known 1"));
        assert_eq!(
            judge_selection("driver", "node", DEV, &rows, &leak).1.len(),
            1
        );
        for bad in ["@checked+checked", "@dev+optimized", "node@", "@checked+"] {
            assert!(
                parse(&format!("{HEADER}\na.hd\t#9\t{bad}\twhy\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_unlisted_failures_listed_passes_and_missing_cases_are_errors() {
        let rows = rows();
        let outcomes = [
            Outcome {
                path: "a.hd",
                bucket: Some("unsupported:Link".to_owned()),
            },
            Outcome {
                path: "b.hd",
                bucket: None,
            },
        ];
        let (summary, errors) = judge(
            "driver",
            "node",
            Build::default(),
            &rows,
            |_| true,
            &outcomes,
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert!(summary.contains(
            "driver conformance on node: pass 1, known 1, fail 0, unsupported 0, total 2"
        ));
        let (summary, _) = judge("driver", "node", OPTIMIZED, &rows, |_| true, &outcomes);
        assert!(summary.contains("driver conformance on node, optimized pipeline: pass 1"));
        let (_, errors) = judge(
            "driver",
            "wasmtime",
            Build::default(),
            &rows,
            |_| true,
            &outcomes,
        );
        assert_eq!(
            errors,
            ["b.hd passes now: remove its row from KNOWN_FAILURES.tsv"]
        );
        let (_, errors) = judge(
            "driver",
            "node",
            Build::default(),
            &rows,
            |_| true,
            &outcomes[1..],
        );
        assert_eq!(
            errors,
            ["a.hd: no such driver case: remove its row from KNOWN_FAILURES.tsv"]
        );
        let (_, errors) = judge("driver", "node", Build::default(), &[], |_| true, &outcomes);
        assert_eq!(
            errors,
            ["a.hd: unsupported:Link: fix it or list it in KNOWN_FAILURES.tsv with its issue"]
        );
    }

    #[test]
    fn selected_runs_reject_failures_and_unsupported_cases_but_accept_passes() {
        for bucket in [None, Some("fail:mismatch"), Some("unsupported:runtime")] {
            let outcomes = [Outcome {
                path: "selected.hd",
                bucket: bucket.map(str::to_owned),
            }];
            let (_, errors) = judge_selection("driver", "node", Build::default(), &[], &outcomes);
            assert_eq!(
                errors.is_empty(),
                bucket.is_none(),
                "{bucket:?}: {errors:?}"
            );
        }
    }

    #[test]
    fn selected_runs_apply_only_the_selected_known_failure_rows() {
        let known = rows();
        let mut outcomes = [Outcome {
            path: "b.hd",
            bucket: Some("fail:trap".to_owned()),
        }];
        let (summary, errors) =
            judge_selection("driver", "wasmtime", Build::default(), &known, &outcomes);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(summary.contains("pass 0, known 1, fail 0, unsupported 0, total 1"));
        let (_, errors) = judge_selection("driver", "node", Build::default(), &known, &outcomes);
        assert_eq!(
            errors.len(),
            1,
            "an engine-specific row does not hide another engine's failure"
        );
        outcomes[0].bucket = None;
        let (_, errors) =
            judge_selection("driver", "wasmtime", Build::default(), &known, &outcomes);
        assert_eq!(
            errors,
            ["b.hd passes now: remove its row from KNOWN_FAILURES.tsv"]
        );
        let (_, errors) = judge_selection("driver", "node", Build::default(), &known, &outcomes);
        assert!(
            errors.is_empty(),
            "unselected known rows do not make missing-case errors"
        );
    }
}
