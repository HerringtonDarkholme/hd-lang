//! Capability grants as `hd` applies them before a program starts: the
//! package's `[capabilities]` table and the command's `--cap` flags
//! (Capability Grants, Grant Precedence). The program `hd` refuses a totally
//! denied need (`selfhost/src/command/denied.hd`).

use std::path::Path;

use hd_project::Grant;
use hd_run::{GrantValue, Grants};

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
