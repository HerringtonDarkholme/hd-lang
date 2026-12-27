//! Capability grants as `hd` applies them before a program starts: the
//! package's `[capabilities]` table and the command's `--cap` flags
//! (Capability Grants, Grant Precedence). The program `hd` refuses a totally
//! denied need (`selfhost/src/command/denied.hd`).

use std::path::Path;

use hd_base::wire::{Reader, Writer};
use hd_diag::Code;
use hd_project::{Grant, SourceSet as _};
use hd_run::{GrantValue, Grants};

use crate::asked::{self, Question};
use crate::report::{Diag, Edit, Fix};

/// Combine the root's production and development tables before applying flags.
/// Denial is sticky; unrestricted grants subsume scopes; scoped grants unite.
pub(crate) fn development_grants(
    base: &[(String, Grant)],
    dev: &[(String, Grant)],
) -> Vec<(String, Grant)> {
    let mut merged = std::collections::BTreeMap::<String, Grant>::new();
    for (key, grant) in base.iter().chain(dev) {
        merged
            .entry(key.clone())
            .and_modify(|old| {
                *old = match (&*old, grant) {
                    (Grant::Deny, _) | (_, Grant::Deny) => Grant::Deny,
                    (Grant::All, _) | (_, Grant::All) => Grant::All,
                    (Grant::Scopes(a), Grant::Scopes(b)) => {
                        let mut scopes = a.clone();
                        for scope in b {
                            if !scopes.contains(scope) {
                                scopes.push(scope.clone());
                            }
                        }
                        Grant::Scopes(scopes)
                    }
                };
            })
            .or_insert_with(|| grant.clone());
    }
    merged.into_iter().collect()
}

/// Check the actual root entry rows, including unused written requirements.
pub(crate) fn required(program: &crate::disk::Program, out: &hd_driver::Output) -> Vec<Diag> {
    if program.single_file || program.package_dir.is_none() || out.entry_capabilities.is_empty() {
        return Vec::new();
    }
    let Some(bytes) = program.sources.read("hd.toml") else {
        return Vec::new();
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Vec::new();
    };
    let listed = |table: &[(String, Grant)], selectors: &[String]| {
        table.iter().any(|(key, _)| selectors.contains(key))
    };
    let missing: Vec<_> = out
        .entry_capabilities
        .iter()
        .filter(|need| {
            !listed(&program.capabilities, &need.selectors)
                && (need.entry == hd_driver::CapabilityEntry::Main
                    || !listed(&program.dev_capabilities, &need.selectors))
        })
        .collect();
    let production: Vec<_> = missing
        .iter()
        .filter(|n| n.entry == hd_driver::CapabilityEntry::Main)
        .map(|n| n.selectors[0].clone())
        .collect();
    let development: Vec<_> = missing
        .iter()
        .filter(|need| need.entry != hd_driver::CapabilityEntry::Main)
        .map(|need| need.selectors[0].clone())
        .collect();
    let fix = |keys: &[String], development: bool| {
        if keys.is_empty() {
            return None;
        }
        let mut question = Writer::default();
        question.str(text);
        question.len_of(keys);
        for key in keys {
            question.str(key);
        }
        question.u8(development.into());
        // Without an answer the diagnostic has no fix.
        let answer = asked::ask(Question::Insertion, question.bytes).ok()?;
        let mut r = Reader::new(&answer);
        let (found, at, text) = (r.u8() == 1, r.u32(), r.str().to_owned());
        (found && r.ok()).then(|| Fix {
            message: "list the missing capabilities in hd.toml".to_owned(),
            exact: true,
            edits: vec![Edit {
                file: "hd.toml".to_owned(),
                start: at,
                end: at,
                text,
            }],
        })
    };
    // Keep main fixes stable across the library/test checks. When both tables
    // insert at EOF, hd check --fix applies the overlapping development fix next round.
    let production_fix = fix(&production, false);
    let development_fix = fix(&development, true);
    missing
        .into_iter()
        .map(|need| {
            let who = match &need.entry {
                hd_driver::CapabilityEntry::Main => "`main`".to_owned(),
                hd_driver::CapabilityEntry::Task => "the task".to_owned(),
                hd_driver::CapabilityEntry::Test(name) => format!("test `{name}`"),
            };
            let row = if need.written_row {
                let row = out.texts[need.span.file.idx()]
                    .get(need.span.lo as usize..need.span.hi as usize)
                    .unwrap_or("")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(" in `{row}`")
            } else {
                String::new()
            };
            let tables = if need.entry == hd_driver::CapabilityEntry::Main {
                "`[capabilities]` in hd.toml does not list it"
            } else {
                "neither `[capabilities]` nor `[dev-capabilities]` in hd.toml lists it"
            };
            let mut diag = Diag::error(
                Some(Code::MissingCapability),
                &format!("{who} requires `{}`{row}, but {tables}", need.selectors[0]),
            );
            let (file, line, column) = out.locate(need.span);
            let (_, end_line, end_column) = out.locate(need.span.after());
            diag.file = Some(file);
            diag.line = Some(line);
            diag.column = Some(column);
            diag.end_line = Some(end_line);
            diag.end_column = Some(end_column);
            diag.fixes
                .extend(if need.entry == hd_driver::CapabilityEntry::Main {
                    production_fix.clone()
                } else {
                    development_fix.clone()
                });
            diag
        })
        .collect()
}

/// The entries of a table or of the flags, as `Grants` reads them.
fn valued(grants: &[(String, Grant)]) -> Vec<(String, GrantValue)> {
    grants.iter().map(|(k, g)| (k.clone(), value(g))).collect()
}

fn value(g: &Grant) -> GrantValue {
    match g {
        Grant::All => GrantValue::All,
        Grant::Deny => GrantValue::Deny,
        Grant::Scopes(list) => GrantValue::Scopes(list.clone()),
    }
}

/// The program's grant (Grant Precedence): the package's table, whose
/// path entries are relative to `table_dir`, and the flags, whose path
/// entries are relative to the working directory
/// (`cli.cap.scope.path.relative`).
pub(crate) fn grants(
    table: &[(String, Grant)],
    table_dir: &Path,
    flags: &[(String, Grant)],
) -> Grants {
    let cwd = std::env::current_dir().unwrap_or_else(|_| table_dir.to_path_buf());
    Grants::resolve(&valued(table), table_dir, &valued(flags), &cwd)
}

/// A test case's grant (`cli.test.env.grant.combined`): the package's
/// production and development tables and the flags of `hd test` by Grant
/// Precedence, with `FsRead` covering the package directory and the case's
/// temporary directory and `FsWrite` that directory, as
/// `cli.test.env.grant.fs-read`, `.fs-write` and `.fs-added` say.
pub(crate) fn test_grants(
    table: &[(String, Grant)],
    package_dir: &Path,
    flags: &[(String, Grant)],
    temp_dir: &Path,
) -> Grants {
    let cwd = std::env::current_dir().unwrap_or_else(|_| package_dir.to_path_buf());
    let (table, flags) = (valued(table), valued(flags));
    Grants::for_test(&table, package_dir, &flags, &cwd, temp_dir)
}

#[cfg(test)]
mod development_tests {
    use super::*;

    #[test]
    fn development_grants_preserve_denials_and_unite_scopes() {
        let scopes = |xs: &[&str]| Grant::Scopes(xs.iter().map(|s| (*s).to_owned()).collect());
        let base = vec![
            ("Http".into(), scopes(&["base", "both"])),
            ("Process".into(), Grant::Deny),
            ("FsRead".into(), Grant::All),
        ];
        let dev = vec![
            ("Http".into(), scopes(&["both", "dev"])),
            ("Process".into(), Grant::All),
            ("FsRead".into(), scopes(&["dev"])),
            ("Console".into(), Grant::All),
        ];
        let combined = development_grants(&base, &dev);
        assert!(combined.contains(&("Http".into(), scopes(&["base", "both", "dev"]))));
        assert!(combined.contains(&("Process".into(), Grant::Deny)));
        assert!(combined.contains(&("FsRead".into(), Grant::All)));
        assert!(combined.contains(&("Console".into(), Grant::All)));
        assert_eq!(
            development_grants(
                &[("Console".into(), Grant::All)],
                &[("Console".into(), Grant::Deny)]
            ),
            vec![("Console".into(), Grant::Deny)]
        );
    }
}
