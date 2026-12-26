//! `hd fmt [--check] [FILE...]` (Formatting, `cli.fmt.*`): each `.hd` file of
//! the selected packages, or the named FILEs, through one
//! [`Formatter`].
//! No other module is read and no type is checked (`cli.fmt.no-check`).

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hd_base::lines::LineIndex;

use crate::formatter::{Formatter, Refused};
use crate::report::{self, Diag};
use crate::{HD_FAILURE, disk, fail};

pub(crate) fn command(args: &[OsString]) -> ExitCode {
    let mut check = false;
    let mut files = Vec::new();
    let mut flags = crate::Flags::default();
    let mut i = 0;
    while i < args.len() {
        // `cli.jobs` is accepted; files are formatted one by one.
        match flags.take(args, &mut i, &[crate::Flag::Jobs, crate::Flag::Package]) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => return fail(&e),
        }
        let a = &args[i];
        i += 1;
        let text = a.to_string_lossy();
        if text == "--check" {
            check = true;
        } else if text.starts_with('-') {
            return fail(&format!("`hd fmt` has no option `{text}`"));
        } else {
            let path = PathBuf::from(a);
            let shown = path.to_string_lossy().into_owned();
            files.push((path, shown));
        }
    }
    if !files.is_empty() && !flags.packages.is_empty() {
        return fail("`hd fmt` takes FILEs or `-p NAME`, not both");
    }
    // Each file to format: its path on disk and the path to show.
    if files.is_empty() {
        let targets = match disk::targets(&flags.packages) {
            Ok(targets) => targets,
            Err(e) => return fail(&e),
        };
        let roots: Vec<_> = match targets.members {
            Some(members) => (members.into_iter())
                .map(|m| (m.directory, Some(m.shown)))
                .collect(),
            None => match targets.package {
                Some(root) => vec![(root, None)],
                None => {
                    return fail(
                        "outside any package, `hd fmt` needs a FILE; pass one, or create a package with `hd new`",
                    );
                }
            },
        };
        // cost: reuse command scope once, then discover each selected package
        // once; formatting below reads each selected file once, in order.
        for (root, member) in roots {
            // `cli.fmt.package`: the source root, the test root and `tasks`.
            let sources = match hd_deps::sources(&root) {
                Ok(sources) => sources,
                Err(e) => return fail(&e),
            };
            files.extend(sources.files.iter().map(|listed| {
                let on_disk = match listed.strip_prefix("src/") {
                    Some(rest) => format!("{}/{rest}", sources.directory),
                    None => listed.clone(),
                };
                let path = root.join(&on_disk);
                let shown = match &member {
                    Some(member) => format!("{member}/{on_disk}"),
                    None => on_disk,
                };
                (path, shown)
            }));
        }
    }
    let mut failed = false;
    let mut unformatted = false;
    let mut formatter = Formatter::default();
    for (path, shown) in files {
        match format_one(&mut formatter, &path, &shown, check) {
            Ok(changed) => unformatted |= changed,
            Err(diags) => {
                failed = true;
                eprint!("{}", report::lines(&diags, false));
            }
        }
    }
    if failed {
        ExitCode::from(HD_FAILURE)
    } else if check && unformatted {
        // `cli.exit.fmt-check`.
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Formats one file: whether formatting changes it, or the diagnostics
/// that leave it untouched (`cli.fmt.syntax-error`). `--check` prints the
/// path of a file that would change and writes nothing (`cli.fmt.check`);
/// otherwise a changed file is replaced whole, through a temporary file.
fn format_one(
    formatter: &mut Formatter,
    path: &Path,
    shown: &str,
    check: bool,
) -> Result<bool, Vec<Diag>> {
    let error = |e: std::io::Error| vec![Diag::error(None, &format!("{shown}: {e}"))];
    // Resolve the whole path once, including linked parent directories.
    // Stage beside the file we read so rename preserves every link.
    let target = hd_run::canonicalize(path).map_err(error)?;
    let text = std::fs::read_to_string(&target).map_err(error)?;
    let laid_out = formatter.format(&text).map_err(|refused| match refused {
        Refused::Syntax(diags) => syntax_errors(&text, shown, &diags),
        // A formatter that failed is a bug of `hd`, not a mistake in the file.
        Refused::Stage(why) => vec![Diag::error(None, &why).at(shown, None)],
    })?;
    if laid_out == text {
        return Ok(false);
    }
    if check {
        // Windows can expand short names or change case even without
        // a link. Check the supplied path itself, including directories.
        // cost: only for changed --check files, at most one metadata
        // lookup per nonempty component, stopping at the first link.
        if path
            .ancestors()
            .take_while(|part| !part.as_os_str().is_empty())
            .any(Path::is_symlink)
        {
            println!("{}", target.display());
        } else {
            println!("{shown}");
        }
        return Ok(true);
    }
    // The target can have any extension and share a directory with
    // unrelated files. Never truncate a pre-existing staging path.
    let temp = target.with_added_extension("fmt-tmp");
    let mut file = std::fs::File::create_new(&temp).map_err(error)?;
    let written = file.write_all(laid_out.as_bytes());
    drop(file);
    if let Err(e) = written.and_then(|()| std::fs::rename(&temp, &target)) {
        let _ = std::fs::remove_file(&temp);
        return Err(error(e));
    }
    Ok(true)
}

/// The diagnostics of a file that does not parse, each at its line and
/// column through one line index of the file.
fn syntax_errors(text: &str, shown: &str, diags: &[hd_diag::Diagnostic]) -> Vec<Diag> {
    let lines = LineIndex::new(text.as_bytes());
    diags
        .iter()
        .map(|d| {
            let (line, column) = lines.line_column((d.primary.lo as usize).min(text.len()));
            let error = Diag::error(
                Some(d.code),
                "the file does not parse, so `hd fmt` leaves it as it is",
            );
            let mut out = error.at(shown, Some(line));
            out.column = Some(column);
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use hd_base::{FileId, Span};
    use hd_diag::{Code, Diagnostic};

    /// #1850: a file of n syntax errors is located through one line
    /// index, not one scan from its start per error.
    #[test]
    fn syntax_errors_index_their_file_once() {
        for lines in [2000_u32, 20_000] {
            let n = lines as usize;
            let text = "x\n".repeat(n);
            let file = FileId::from_raw(0);
            let diags: Vec<_> = (0..lines)
                .map(|line| {
                    let (lo, hi) = (2 * line, 2 * line + 1);
                    Diagnostic::error(Code::SyntaxError, Span { file, lo, hi }, "")
                })
                .collect();
            let (errors, indexed) =
                hd_base::lines::count_indexed_bytes(|| super::syntax_errors(&text, "a.hd", &diags));
            assert_eq!(indexed, text.len() as u64, "{n} errors");
            assert_eq!(errors.len(), n);
            assert_eq!(errors.last().and_then(|d| d.line), Some(n));
        }
    }
}
