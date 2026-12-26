//! `hd check --fix` and `hd lint --fix` on the compiler's side: the package's
//! files, the checks of their texts, and the writes. An hd program decides
//! which fix-its to apply, `selfhost/src/diag/fix.hd`, and asks for each
//! check and write (`selfhost/src/diag/jobs.hd`).
//! `crates/hd_command/DESIGN.md` §7.6 has the design.
//!
//! Edits are tried in memory, through `DiskSources::set_text`, and only the
//! files they change are written at the end, each through a temporary file.
//! Dependencies and `std` are never among the files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use hd_driver::diagnostics::encode;
use hd_project::SourceSet as _;

use crate::linter::Linter;
use crate::report::{self, Diag};
use crate::{HD_FAILURE, check_cmd, disk, fail};

/// One file that a fix may change.
struct File {
    /// Its path as the sources list it, and where it is on disk.
    listed: String,
    path: PathBuf,
}

pub(crate) fn command(command: &str, lint: Option<&Arc<Linter>>) -> ExitCode {
    let found = match disk::targets(&[]) {
        Ok(found) => found,
        Err(e) => return fail(&e),
    };
    if found.workspace.is_some() {
        return fail(&format!(
            "`hd {command} --fix` works on one package, and this is a workspace root; run it in a member's directory"
        ));
    }
    let Some(root) = found.package else {
        return fail(&crate::no_package(command));
    };
    let sources = match disk::load_package(&root) {
        Ok(program) => program.sources,
        Err(e) => return fail(&e),
    };
    // Each file by the path its diagnostics name, which orders them.
    let mut found: BTreeMap<String, (File, String)> = BTreeMap::new();
    let mut add = |shown: String, listed: String, path: PathBuf| {
        if let Ok(text) = std::fs::read_to_string(&path) {
            found.insert(shown, (File { listed, path }, text));
        }
    };
    for e in sources.list() {
        let path = sources.disk_path(&e.path);
        add(sources.display(&e.path), e.path, path);
    }
    // Capability fixes may also insert grants into the package manifest.
    // It remains outside the source list, so it is never parsed as HD.
    let manifest = "hd.toml".to_owned();
    add(manifest.clone(), manifest, root.join("hd.toml"));
    let (files, texts): (Vec<File>, Vec<(String, String)>) = found
        .into_iter()
        .map(|(shown, (file, text))| (file, (shown, text)))
        .unzip();
    let check = |changed: &[(usize, &str)]| {
        // What the package grants and requires is of the manifest as fixed.
        let fixed = changed.iter().find(|(f, _)| files[*f].listed == "hd.toml");
        match disk::load_package_with(&root, fixed.map(|&(_, text)| text)) {
            Ok(mut program) => {
                for (file, text) in changed {
                    program.sources.set_text(&files[*file].listed, text);
                }
                check_cmd::fix_package(program, lint.cloned())
            }
            Err(e) => vec![Diag::error(None, &e)],
        }
    };
    let mut package = |request: &str| match Request::read(request) {
        Some(Request::Check(changed)) => encode(&check(&changed)),
        Some(Request::Write(file, text)) => write_file(&files[file].path, &texts[file].1, text)
            .err()
            .unwrap_or_default()
            .into_bytes(),
        // ruled out: the program and this side are of one build. An answer
        // that is no list of reports stops the program.
        None => Vec::new(),
    };
    match report::fix(lint.is_some(), &texts, &mut package) {
        Ok((text, failed)) => {
            eprint!("{text}");
            // A fixing check or lint has the command's ordinary status rule.
            if failed {
                ExitCode::from(HD_FAILURE)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => fail(&e),
    }
}

/// What the program asks for (`selfhost/src/diag/jobs.hd`).
#[derive(Debug, PartialEq, Eq)]
enum Request<'a> {
    /// The diagnostics of the package with these texts, each by its file's
    /// index.
    Check(Vec<(usize, &'a str)>),
    /// This text in this file.
    Write(usize, &'a str),
}

impl<'a> Request<'a> {
    /// cost: one search for each line feed that ends a header.
    fn read(request: &'a str) -> Option<Self> {
        let (head, mut rest) = request.split_once('\n')?;
        if let Some(file) = head.strip_prefix("write ") {
            return Some(Request::Write(file.parse().ok()?, rest));
        }
        if head != "check" {
            return None;
        }
        let mut changed = Vec::new();
        while !rest.is_empty() {
            let (head, texts) = rest.split_once('\n')?;
            let (file, len) = head.split_once(' ')?;
            let (text, after) = texts.split_at_checked(len.parse().ok()?)?;
            changed.push((file.parse().ok()?, text));
            rest = after;
        }
        Some(Request::Check(changed))
    }
}

/// Replaces the file at `path` with `text`, through a temporary file
/// beside it, unless it no longer holds `before`: a file edited while
/// fixing ran is left as it is.
fn write_file(path: &Path, before: &str, text: &str) -> Result<(), String> {
    let now = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if now != before {
        return Err("the file changed while fixes ran, so it is left as it is".to_owned());
    }
    let temp = path.with_extension("hd.fix-tmp");
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            e.to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::Request;

    #[test]
    fn a_request_gives_each_text_whole() {
        for (request, read) in [
            ("check\n", Some(Request::Check(vec![]))),
            (
                "check\n1 5\nyaé\n12 0\n3 4\n1 2\n",
                Some(Request::Check(vec![(1, "yaé\n"), (12, ""), (3, "1 2\n")])),
            ),
            ("write 1\n1 2\n", Some(Request::Write(1, "1 2\n"))),
            ("write 1\n", Some(Request::Write(1, ""))),
            ("check\n1 5\nya", None),
            ("check\n1 3\nyaé\n", None),
            ("next", None),
        ] {
            assert_eq!(Request::read(request), read, "{request:?}");
        }
    }
}
