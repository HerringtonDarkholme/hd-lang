//! The dependency commands (Dependency Commands, `cli.dep.*`):
//! `hd add`, `hd update`, `hd remove` and `hd fetch`. Each computes its
//! whole result first, the edited `hd.toml` and the tidied `hd.sum`, and
//! writes last, so an error leaves both files as they were
//! (`cli.dep.unchanged-on-error`). None asks a question
//! (`cli.dep.no-question`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hd_deps::{Change, Edits, Mode, Refused, Remote, Start, Sum};
use hd_diag::Code;

use crate::report::{Diag, Reporter};
use crate::{HD_FAILURE, disk, fail};

/// The package a dependency command edits (`cli.dep.package-only`,
/// `cli.dep.workspace-member-only`).
fn package(command: &str) -> Result<(PathBuf, Start), String> {
    let targets = disk::targets(&[])?;
    if targets.workspace.is_some() {
        return Err(format!(
            "`hd {command}` edits one package's requirements, and this is a workspace root; run it in a member's directory"
        ));
    }
    targets.package.zip(targets.start).ok_or_else(|| {
        format!(
            "`hd {command}` works on a package, and no `hd.toml` is at or above here; create a package with `hd new`"
        )
    })
}

/// The words of a dependency command, with `--format` taken out
/// (`cli.json.commands`).
fn words(args: &[OsString]) -> Result<(bool, Vec<String>), String> {
    let mut flags = crate::Flags::default();
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if !flags.take(args, &mut i, &[crate::Flag::Format])? {
            out.push(args[i].to_string_lossy().into_owned());
            i += 1;
        }
    }
    Ok((flags.json, out))
}

/// The package a command edits, with its manifest and where selection
/// starts.
struct Target {
    command: &'static str,
    root: PathBuf,
    /// The canonical package directory, which file names in messages are
    /// shown from.
    shown: PathBuf,
    /// The directory of the `hd.sum` the package uses: its own, or its
    /// workspace's (`module.workspace.sum`).
    sum_dir: PathBuf,
    /// The packages selection starts at: the package, and the other
    /// members of its workspace.
    members: Vec<PathBuf>,
    text: String,
}

impl Target {
    fn open(command: &'static str) -> Result<Target, String> {
        let (root, start) = package(command)?;
        let path = root.join("hd.toml");
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        disk::parse_manifest(&text).map_err(|e| format!("hd.toml: {e}"))?;
        let shown = hd_run::canonicalize(&root).unwrap_or_else(|_| root.clone());
        Ok(Target {
            command,
            root,
            shown,
            sum_dir: start.sum_directory,
            members: start.members,
            text,
        })
    }

    /// The package, for the stage that plans the change. The directory is
    /// checked to be text by the selection that every command ends with.
    fn edits(&self) -> Edits<'_> {
        Edits {
            directory: self.shown.to_str().unwrap_or_default(),
            text: &self.text,
        }
    }
}

/// The text of `hd.sum` to write, if it differs from what the file holds.
/// With no file and no entry there is nothing to write (`cli.dep.path`).
fn sum_to_write(old: Option<&str>, sum: &Sum) -> Result<Option<String>, String> {
    let new = sum.text()?;
    Ok(match old {
        Some(old) if old == new => None,
        None if new.is_empty() => None,
        _ => Some(new),
    })
}

/// Writes every file, each through a temporary file beside it, so a file
/// is never half written and a failure to stage one changes none.
pub(crate) fn write_files(files: &[(PathBuf, String)]) -> Result<(), String> {
    let mut staged: Vec<(PathBuf, &Path)> = Vec::new();
    for (path, text) in files {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, text) {
            for (done, _) in &staged {
                let _ = std::fs::remove_file(done);
            }
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{}: {e}", path.display()));
        }
        staged.push((tmp, path));
    }
    for (tmp, path) in staged {
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// The `hd.sum` in `sum_dir`, or the reported error of why it cannot be
/// read.
fn read_sum(rep: &mut Reporter, shown: &Path, sum_dir: &Path) -> Result<Sum, ExitCode> {
    sum_in(sum_dir).map_err(|(line, message)| {
        let file = shown_from(shown, &sum_dir.join("hd.sum"));
        rep.diag(&Diag::error(None, &message).at(&file, Some(line as usize)));
        rep.finish(HD_FAILURE)
    })
}

/// The `hd.sum` in `dir`, empty when it has none, or the line and message
/// of why it cannot be read.
fn sum_in(dir: &Path) -> Result<Sum, (u32, String)> {
    match std::fs::read_to_string(dir.join("hd.sum")) {
        Ok(text) => Sum::parse(&text).map_err(|e| (e.line, e.message)),
        Err(_) => Ok(Sum::default()),
    }
}

/// `path` as shown from the directory `from`: relative to it when both
/// are below one directory, else as it is.
fn shown_from(from: &Path, path: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = path.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.display().to_string();
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - common];
    parts.extend(
        to[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

/// A dependency problem as a diagnostic at its line of `hd.toml`, shown
/// from the directory `from`.
fn problem_diag(from: &Path, p: &hd_deps::Problem) -> Diag {
    let file = shown_from(from, &p.place.directory.join("hd.toml"));
    Diag::error(p.code, &p.message).at(&file, Some(p.place.line as usize))
}

/// Whether `dir` holds a manifest that declares a package
/// (`module.path-dep.no-package`).
fn declares_package(dir: &Path) -> Result<bool, String> {
    let path = dir.join("hd.toml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(false);
    };
    let read = disk::parse_manifest(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(!read.manifest.name.is_empty())
}

/// A rule that the manifest shown as `file` breaks.
fn manifest_diag(problem: &hd_deps::ManifestProblem, file: &str) -> Diag {
    Diag::error(Some(problem.code), &problem.message).at(file, Some(problem.line as usize))
}

/// Each member's requirements that break a rule of the manifest alone
/// (`cli.dep.invalid`), or whose path names no package
/// (`module.path-dep.no-package`); selection leaves them out. `edited` is
/// the manifest a command is about to write, read in place of its file.
fn invalid_diags(
    shown: &Path,
    members: &[PathBuf],
    edited: Option<Edits<'_>>,
) -> Result<Vec<Diag>, String> {
    let mut diags = Vec::new();
    for dir in members {
        let path = dir.join("hd.toml");
        let replaced =
            edited.filter(|e| hd_run::canonicalize(dir).is_ok_and(|d| d == Path::new(e.directory)));
        let text = match replaced {
            Some(e) => Ok(e.text.to_owned()),
            None => std::fs::read_to_string(&path).map_err(|e| e.to_string()),
        };
        let read = match text.and_then(|t| disk::parse_manifest(&t).map_err(|e| e.to_string())) {
            Ok(read) => read,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let file = shown_from(shown, &hd_run::canonicalize(&path).unwrap_or(path));
        if let Some(p) = &read.name_problem {
            diags.push(manifest_diag(p, &file));
        }
        let (m, own) = (read.manifest, read.problems);
        for p in &own {
            if p.code == Code::InvalidRequirement {
                diags.push(manifest_diag(p, &file));
            }
        }
        // A path requirement names a package (`module.path-dep.no-package`).
        for r in m.dependencies.iter().chain(&m.dev_dependencies) {
            let Some(path) = &r.path else { continue };
            if own.iter().any(|p| p.line == r.line) {
                continue;
            }
            match declares_package(&dir.join(path)) {
                Ok(true) => {}
                Ok(false) => diags.push(
                    Diag::error(
                        Some(Code::InvalidRequirement),
                        &format!(
                            "`{}` requires the directory `{path}`, which holds no package: it has no `hd.toml` with a `[package]` section",
                            r.key
                        ),
                    )
                    .at(&file, Some(r.line as usize)),
                ),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(diags)
}

/// Drops the position of each diagnostic at `line` of `file`: that line of
/// the manifest to write is not in the manifest on disk.
fn unplace(diags: &mut [Diag], file: &str, line: u32) {
    for d in diags {
        if d.file.as_deref() == Some(file) && d.line == Some(line as usize) {
            d.file = None;
            d.line = None;
            d.column = None;
        }
    }
}

/// The part of a command after it has changed the manifest
/// (`cli.dep.select`, `cli.dep.tidy-assets`): selects for the package with
/// `change.edited` as its `hd.toml`, fetches each version the cache lacks, then
/// writes the manifest and an `hd.sum` that holds one line for each
/// selected version, one for each manifest selection read, and no other
/// entry. A version's existing line is kept (`cli.sum.keep`). On any
/// error nothing is written (`cli.dep.unchanged-on-error`).
fn commit(
    rep: &mut Reporter,
    target: &Target,
    change: &Change,
    remote: &mut Remote,
) -> Result<(), ExitCode> {
    let Change {
        edited, new_lines, ..
    } = change;
    let edit = Edits {
        text: edited,
        ..target.edits()
    };
    let own = shown_from(&target.shown, &target.shown.join("hd.toml"));
    let mut diags = match invalid_diags(&target.shown, &target.members, Some(edit)) {
        Ok(d) => d,
        Err(e) => return Err(rep.command_fail(target.command, &e)),
    };
    for &line in new_lines {
        unplace(&mut diags, &own, line);
    }
    if rep.diags(&diags) {
        return Err(rep.finish(HD_FAILURE));
    }
    let sum = read_sum(rep, &target.shown, &target.sum_dir)?;
    let sel = remote
        .select(&target.members, Some(edit), &sum, Mode::Record)
        .map_err(|e| rep.command_fail(target.command, &e))?;
    if !sel.problems.is_empty() {
        let mut diags: Vec<Diag> = sel
            .problems
            .iter()
            .map(|p| problem_diag(&target.shown, p))
            .collect();
        for &line in new_lines {
            unplace(&mut diags, &own, line);
        }
        rep.diags(&diags);
        return Err(rep.finish(HD_FAILURE));
    }
    #[cfg(feature = "wasmtime")]
    let mut sel = sel;
    #[cfg(feature = "wasmtime")]
    match crate::native_fetch::prepare(remote, &target.members, Some(edit)) {
        Ok(pins) => sel.sums.extend(pins),
        Err(diags) => {
            rep.diags(&diags);
            return Err(rep.finish(HD_FAILURE));
        }
    }
    let mut files = Vec::new();
    if *edited != target.text {
        files.push((target.root.join("hd.toml"), edited.clone()));
    }
    let sum_path = target.sum_dir.join("hd.sum");
    let old = std::fs::read_to_string(&sum_path).ok();
    match sum_to_write(old.as_deref(), &Sum { entries: sel.sums }) {
        Ok(Some(text)) => files.push((sum_path, text)),
        Ok(None) => {}
        Err(e) => return Err(rep.command_fail(target.command, &e)),
    }
    write_files(&files).map_err(|e| rep.command_fail(target.command, &e))
}

/// The end of a command whose change the stage planned: the refusal, or the
/// change once [`commit`] wrote it, with what the stage says of it.
fn finish(
    rep: &mut Reporter,
    json: bool,
    target: &Target,
    planned: Result<Change, Refused>,
    remote: &mut Remote,
) -> ExitCode {
    let change = match planned {
        Ok(change) => change,
        Err(refused) if refused.usage => {
            return rep.command_fail(target.command, &refused.message);
        }
        Err(refused) => {
            rep.diag(&Diag::error(refused.code, &refused.message));
            return rep.finish(HD_FAILURE);
        }
    };
    if let Err(code) = commit(rep, target, &change, remote) {
        return code;
    }
    if !json {
        for line in &change.lines {
            println!("{line}");
        }
    }
    for note in &change.notes {
        eprintln!("hd: note: {note}");
    }
    rep.finish(0)
}

/// `hd add [--dev] [--name NAME] TARGET[@QUERY]...`
/// (`cli.dep.add.target`, `cli.dep.add.check`, `cli.dep.add.lower`,
/// `cli.dep.add.dev`, `cli.dep.add.other-table`, `cli.dep.add.several`,
/// `cli.dep.add.report*`, Targets, Version Queries, Dependency Keys).
#[allow(clippy::too_many_lines)]
pub(crate) fn add(args: &[OsString]) -> ExitCode {
    let (json, words) = match words(args) {
        Ok(w) => w,
        Err(e) => return fail(&e),
    };
    let mut rep = Reporter::stdout(json);
    let mut dev = false;
    let mut name: Option<String> = None;
    let mut operands = Vec::new();
    let mut words = words.into_iter();
    while let Some(w) = words.next() {
        match w.as_str() {
            "--dev" => dev = true,
            "--name" => match words.next() {
                Some(n) => name = Some(n),
                None => return rep.command_fail("add", "`--name` takes the key NAME"),
            },
            option if option.starts_with("--name=") => {
                name = Some(option["--name=".len()..].to_owned());
            }
            option if option.starts_with('-') => {
                return rep.command_fail("add", &format!("`hd add` has no option `{option}`"));
            }
            _ => operands.push(w),
        }
    }
    if operands.is_empty() {
        return rep.command_fail(
            "add",
            "`hd add` takes one or more targets, as `hd add acme/json` or `hd add ../billing`",
        );
    }
    // `cli.dep.key.name-flag.one`.
    if name.is_some() && operands.len() > 1 {
        return rep.command_fail(
            "add",
            "`--name` gives the key of one target, and this command has several; add them one at a time",
        );
    }
    let target = match Target::open("add") {
        Ok(t) => t,
        Err(e) => return rep.command_fail("add", &e),
    };
    let from = match std::env::current_dir() {
        Ok(d) => d,
        Err(e) => return rep.command_fail("add", &e.to_string()),
    };
    let mut remote = Remote::new(crate::cache_root());
    let planned = remote.add(target.edits(), &operands, name.as_deref(), dev, &from);
    finish(&mut rep, json, &target, planned, &mut remote)
}

/// `hd update [NAME[@QUERY]]` (`cli.dep.update`, `cli.dep.update.release`,
/// `cli.dep.update.network`, `cli.dep.update.dev`,
/// `cli.dep.update.query`).
pub(crate) fn update(args: &[OsString]) -> ExitCode {
    let (json, words) = match words(args) {
        Ok(w) => w,
        Err(e) => return fail(&e),
    };
    let mut rep = Reporter::stdout(json);
    let (name, query) = match words.as_slice() {
        [] => (None, None),
        [n] if !n.starts_with('-') => n
            .split_once('@')
            .map_or((Some(n.as_str()), None), |(n, q)| (Some(n), Some(q))),
        [n, ..] if n.starts_with('-') => {
            return rep.command_fail("update", &format!("`hd update` has no option `{n}`"));
        }
        _ => return rep.command_fail("update", "`hd update` takes at most one NAME"),
    };
    let target = match Target::open("update") {
        Ok(t) => t,
        Err(e) => return rep.command_fail("update", &e),
    };
    let mut remote = Remote::new(crate::cache_root());
    let planned = remote.update(target.edits(), name, query);
    finish(&mut rep, json, &target, planned, &mut remote)
}

/// `hd remove NAME` (`cli.dep.remove`, `cli.dep.edit`,
/// `cli.dep.edit.empty-table`, `cli.dep.tidy-assets`,
/// `cli.dep.unchanged-on-error`).
pub(crate) fn remove(args: &[OsString]) -> ExitCode {
    let (json, words) = match words(args) {
        Ok(w) => w,
        Err(e) => return fail(&e),
    };
    let mut rep = Reporter::stdout(json);
    let name = match words.as_slice() {
        [n] if !n.starts_with('-') => n.clone(),
        [n, ..] if n.starts_with('-') => {
            return rep.command_fail("remove", &format!("`hd remove` has no option `{n}`"));
        }
        _ => return rep.command_fail("remove", "`hd remove` takes one NAME"),
    };
    let target = match Target::open("remove") {
        Ok(t) => t,
        Err(e) => return rep.command_fail("remove", &e),
    };
    let mut remote = Remote::new(crate::cache_root());
    let planned = remote.remove(target.edits(), &name);
    finish(&mut rep, json, &target, planned, &mut remote)
}

/// `hd fetch` (`cli.dep.fetch-assets`, `cli.dep.workspace-fetch`): selects for the
/// package, or for every member of its workspace, fetches each version
/// the cache lacks, and adds each `hd.sum` line the selection needs and
/// the file lacks. It changes no entry (`cli.sum.keep`), and on an error
/// it writes nothing (`cli.dep.unchanged-on-error`). With only path
/// requirements there is no line to add, and no `hd.sum` is written
/// (`cli.dep.path`).
pub(crate) fn fetch(args: &[OsString]) -> ExitCode {
    let (json, words) = match words(args) {
        Ok(w) => w,
        Err(e) => return fail(&e),
    };
    let mut rep = Reporter::stdout(json);
    if let Some(w) = words.first() {
        return rep.fail(&format!("`hd fetch` takes no operand or option `{w}`"));
    }
    let targets = match disk::targets(&[]) {
        Ok(targets) => targets,
        Err(e) => return rep.fail(&e),
    };
    let (shown, sum_dir, members) = if let Some(ws) = targets.workspace {
        let members = targets.members.unwrap_or_default();
        let members = members.into_iter().map(|m| m.directory).collect();
        (ws.clone(), ws, members)
    } else if let Some((root, start)) = targets.package.zip(targets.start) {
        (root, start.sum_directory, start.members)
    } else {
        return rep.fail(
            "`hd fetch` works on a package, and no `hd.toml` is at or above here; create a package with `hd new`",
        );
    };
    let shown = hd_run::canonicalize(&shown).unwrap_or(shown);
    match invalid_diags(&shown, &members, None) {
        Ok(diags) => {
            if rep.diags(&diags) {
                return rep.finish(HD_FAILURE);
            }
        }
        Err(e) => return rep.fail(&e),
    }
    let sum = match read_sum(&mut rep, &shown, &sum_dir) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let mut remote = Remote::new(crate::cache_root());
    let selected = remote.select(&members, None, &sum, Mode::Record);
    let sel = match selected {
        Ok(sel) => sel,
        Err(e) => return rep.fail(&e),
    };
    if !sel.problems.is_empty() {
        for p in &sel.problems {
            rep.diag(&problem_diag(&shown, p));
        }
        return rep.finish(HD_FAILURE);
    }
    #[cfg(feature = "wasmtime")]
    let mut sel = sel;
    #[cfg(feature = "wasmtime")]
    match crate::native_fetch::prepare(&mut remote, &members, None) {
        Ok(pins) => sel.sums.extend(pins),
        Err(diags) => {
            rep.diags(&diags);
            return rep.finish(HD_FAILURE);
        }
    }
    let mut added = sum.clone();
    for (key, hash) in sel.sums {
        added.entries.entry(key).or_insert(hash);
    }
    if added != sum {
        let path = sum_dir.join("hd.sum");
        let written = added.text().and_then(|text| write_files(&[(path, text)]));
        if let Err(e) = written {
            return rep.fail(&e);
        }
    }
    rep.finish(0)
}
