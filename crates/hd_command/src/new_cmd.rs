//! `hd new [--app | --lib | -t TEMPLATE[@QUERY]] [--pages] [--vcs none]
//! [PATH]` (Creating A Package, `cli.new.*`): the files of a new
//! application or library, with a passing integration test, or the files of
//! a template package (`cli.new.template.*`); then a git repository unless
//! asked not to, and membership in an enclosing workspace.

use std::ffi::OsString;
use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use hd_deps::target::TargetForm;

use crate::{disk, fail};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    App,
    Lib,
}

struct Options {
    kind: Option<Kind>,
    pages: bool,
    vcs: bool,
    /// The `TEMPLATE[@QUERY]` word of `--template` (`cli.new.template`).
    template: Option<String>,
    path: Option<PathBuf>,
}

/// The files of a new package, by path below its directory.
type Files = Vec<(String, Vec<u8>)>;

fn options(args: &[OsString]) -> Result<Options, String> {
    let mut o = Options {
        kind: None,
        pages: false,
        vcs: true,
        template: None,
        path: None,
    };
    let mut words = args.iter();
    while let Some(a) = words.next() {
        let text = a.to_string_lossy();
        let kind = match text.as_ref() {
            "--app" => Some(Kind::App),
            "--lib" => Some(Kind::Lib),
            _ => None,
        };
        if let Some(k) = kind {
            if o.kind.is_some_and(|had| had != k) {
                return Err("`hd new` takes `--app` or `--lib`, not both".to_owned());
            }
            o.kind = Some(k);
        } else if text == "--pages" {
            o.pages = true;
        } else if text == "-t" || text == "--template" || text.starts_with("--template=") {
            let value = match text.strip_prefix("--template=") {
                Some(v) => v.to_owned(),
                None => words
                    .next()
                    .map(|v| v.to_string_lossy().into_owned())
                    .ok_or("`--template` needs a value: TEMPLATE[@QUERY]")?,
            };
            if o.template.replace(value).is_some() {
                return Err("`hd new` takes at most one `--template`".to_owned());
            }
        } else if text == "--vcs" || text.starts_with("--vcs=") {
            let value = match text.strip_prefix("--vcs=") {
                Some(v) => v.to_owned(),
                None => words
                    .next()
                    .map(|v| v.to_string_lossy().into_owned())
                    .ok_or("`--vcs` needs a value: `none`")?,
            };
            if value != "none" {
                return Err(format!("`--vcs` takes `none`, not `{value}`"));
            }
            o.vcs = false;
        } else if text.starts_with('-') {
            return Err(format!("`hd new` has no option `{text}`"));
        } else if o.path.replace(PathBuf::from(a)).is_some() {
            return Err("`hd new` takes at most one PATH".to_owned());
        }
    }
    // `cli.new.template.only`.
    if o.template.is_some() {
        let flag = match o.kind {
            Some(Kind::App) => Some("--app"),
            Some(Kind::Lib) => Some("--lib"),
            None => o.pages.then_some("--pages"),
        };
        if let Some(flag) = flag {
            return Err(format!(
                "`--template` takes the template's files as they are, so it takes no `{flag}`"
            ));
        }
    }
    Ok(o)
}

/// Asks a terminal which kind to create, and whether to publish the
/// documentation (`cli.new.kind.ask`, `cli.new.pages.ask`).
fn ask(o: &mut Options) -> Result<(), String> {
    let mut line = String::new();
    let mut prompt = |question: &str| -> Result<String, String> {
        eprint!("{question}");
        let _ = std::io::stderr().flush();
        line.clear();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        Ok(line.trim().to_ascii_lowercase())
    };
    o.kind = match prompt("Create an application or a library? [app/lib] ")?.as_str() {
        "app" | "a" | "application" => Some(Kind::App),
        "lib" | "l" | "library" => Some(Kind::Lib),
        other => return Err(format!("`{other}` is neither `app` nor `lib`")),
    };
    o.pages = matches!(
        prompt("Publish the documentation to GitHub Pages? [y/N] ")?.as_str(),
        "y" | "yes"
    );
    Ok(())
}

/// Whether a package name is a name `hd` accepts: letters, digits, `_` and
/// `-` (`cli.name.hyphen`), starting with a letter or `_`.
fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The files of a new application or library, by path below its
/// directory.
fn files(kind: Kind, name: &str, pages: bool) -> Vec<(String, String)> {
    let ident = hd_project::package_ident(name);
    let mut out = vec![(
        "hd.toml".to_owned(),
        format!("[package]\nname = \"{name}\"\n"),
    )];
    match kind {
        Kind::App => {
            out[0].1.push_str(
                "\n[capabilities]\nConsole = true\nArgs = true\nClock = true\nRandom = true\n\n[dev-capabilities]\nProcess = true\n",
            );
            out.push((
                "src/main.hd".to_owned(),
                "pub fn main() -> void $ Console:\n    println(\"hello, world\")\n".to_owned(),
            ));
            out.push((
                format!("tests/{ident}.hd"),
                format!(
                    "use std.process.Command\nuse std.testing.{{assert_equal, hd_run}}\n\nit(\"prints a greeting\"):\n    let out = hd_run!(Command::new(\"{name}\").clone())\n    assert_equal(out.stdout, \"hello, world\\n\", reason=\"the greeting\")\n    assert_equal(out.status, 0, reason=\"a clean exit\")\n"
                ),
            ));
        }
        Kind::Lib => {
            out.push((
                "src/lib.hd".to_owned(),
                "## Greets `name`.\npub fn greet(name: string) -> string:\n    \"hello, ${name}\"\n"
                    .to_owned(),
            ));
            out.push((
                format!("tests/{ident}.hd"),
                "use pkg.{greet}\nuse std.testing.assert_equal\n\nit(\"greets by name\"):\n    assert_equal(greet(\"world\"), \"hello, world\", reason=\"the greeting\")\n"
                    .to_owned(),
            ));
        }
    }
    if pages {
        out.push((".github/workflows/docs.yml".to_owned(), workflow()));
    }
    out
}

/// The GitHub Pages workflow of `cli.new.pages.workflow`.
fn workflow() -> String {
    let v = env!("CARGO_PKG_VERSION");
    format!(
        "# Written by `hd new --pages` (hd {v}).
name: Docs
on:
  push:
    branches: [main]
  workflow_dispatch:
permissions:
  contents: read
  pages: write
  id-token: write
concurrency:
  group: pages
  cancel-in-progress: false
jobs:
  docs:
    runs-on: ubuntu-latest
    environment:
      name: github-pages
      url: ${{{{ steps.deploy.outputs.page_url }}}}
    steps:
      - uses: actions/checkout@v5
      - uses: hd-lang/setup-hd@{v}
      - run: hd doc --out _site
      - uses: actions/upload-pages-artifact@v4
        with:
          path: _site
      - id: deploy
        uses: actions/deploy-pages@v4
"
    )
}

/// The files of the template that `word` names, with `name` as the name in
/// its `hd.toml`, and the template's `HOST_PATH@VERSION`
/// (`cli.new.template.*`). The template is a fetched target, resolved and
/// fetched into the version cache as a dependency is, so a version the
/// cache holds needs no network; `hd` reads its files and runs none of them.
fn template(
    word: &str,
    name: &str,
) -> Result<(Files, crate::template_links::Plan, String), String> {
    let target = hd_deps::target::parse_target(word)?;
    let TargetForm::Host(host) = target.form else {
        return Err(format!(
            "the template `{word}` is a local path; a template is a repository, named as OWNER/REPO[/DIR], a host path, or a repository URL"
        ));
    };
    let query = hd_deps::query::parse_query(target.query.as_deref())?;
    crate::dep_cmd::remote!(remote);
    let hint = |f| crate::dep_cmd::offline_hint(f, &query, word).1;
    let version = remote.resolve(&host, &query).map_err(hint)?.version;
    let (entry, links) = remote.template_entry(&host, &version).map_err(hint)?;
    let shown = format!("{}@{version}", host.path);
    let read = |path: &str| {
        let full = entry.dir.join(path);
        std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))
    };
    let paths = hd_deps::sum::tree_files(&entry.dir)
        .map_err(|e| format!("{}: {e}", entry.dir.display()))?;
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let mut content = read(&path)?;
        if path == "hd.toml" {
            content = named_manifest(content, name, &shown)?;
        }
        files.push((path, content));
    }
    let links = crate::template_links::Plan::new(&files, &links)?;
    Ok((files, links, shown))
}

/// A template's `hd.toml` with `name` as its package's name
/// (`cli.new.template.name`), its other text as it is.
fn named_manifest(content: Vec<u8>, name: &str, shown: &str) -> Result<Vec<u8>, String> {
    let text = String::from_utf8(content)
        .map_err(|_| format!("the template {shown} has an hd.toml that is not UTF-8"))?;
    let manifest =
        hd_project::parse_manifest(&text).map_err(|e| format!("{shown}: hd.toml: {e}"))?;
    if !manifest.declares_package {
        return Err(format!(
            "the template {shown} is no package: its hd.toml has no [package] section"
        ));
    }
    hd_project::edit::set_key(&text, "package", "name", name)
        .map(String::into_bytes)
        .ok_or_else(|| {
            format!(
                "the template {shown} writes its package's name in a form that `hd new` cannot set; write `name = \"...\"` under [package]"
            )
        })
}

/// Whether `dir` lies inside a git repository (`cli.new.vcs`).
fn in_git_repository(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

pub(crate) fn command(args: &[OsString]) -> ExitCode {
    let mut o = match options(args) {
        Ok(o) => o,
        Err(e) => return fail(&e),
    };
    if o.kind.is_none() && o.template.is_none() {
        // `cli.new.kind.no-terminal`: never a kind of its own choosing.
        if !std::io::stdin().is_terminal() {
            return fail(
                "`hd new` needs `--app` for an application or `--lib` for a library, since standard input is not a terminal to ask",
            );
        }
        if let Err(e) = ask(&mut o) {
            return fail(&e);
        }
    }
    let kind = o.kind.unwrap_or(Kind::App);
    let cwd = match std::env::current_dir() {
        Ok(d) => d,
        Err(e) => return fail(&e.to_string()),
    };
    let dir = match &o.path {
        Some(p) if p != Path::new(".") => cwd.join(p),
        _ => cwd.clone(),
    };
    let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return fail("`hd new` needs a directory with a name");
    };
    if name.contains('.') {
        return fail(&format!(
            "the package name `{name}` contains `.`; a dot separates modules, so choose another name"
        ));
    }
    if !valid_name(&name) {
        return fail(&format!(
            "`{name}` is no package name: it holds letters, digits, `_` and `-`, and starts with a letter or `_`"
        ));
    }
    if name == "std" {
        // `cli.name.std.new`, before any write.
        return fail("no package is named `std`, the standard library's name; choose another name");
    }
    let (files, links, from): (Files, Option<crate::template_links::Plan>, Option<String>) =
        match &o.template {
            Some(word) => match template(word, &name) {
                Ok((files, links, shown)) => (files, Some(links), Some(shown)),
                Err(e) => return fail(&e),
            },
            None => (
                files(kind, &name, o.pages)
                    .into_iter()
                    .map(|(p, t)| (p, t.into_bytes()))
                    .collect(),
                None,
                None,
            ),
        };
    // `cli.new.existing`: one existing file stops it before any write.
    if let Some((path, _)) = files.iter().find(|(p, _)| dir.join(p).exists()) {
        return fail(&format!(
            "`{}` exists already, so `hd new` writes nothing",
            dir.join(path).display()
        ));
    }
    if let Some(links) = &links
        && let Some(path) = links
            .paths()
            .find(|path| dir.join(path).symlink_metadata().is_ok())
    {
        return fail(&format!(
            "`{}` exists already, so `hd new` writes nothing",
            dir.join(path).display()
        ));
    }
    let vcs = o.vcs && !in_git_repository(&dir);
    // `cli.new.template.gitignore`: a template's own `.gitignore` stays.
    let ignore = vcs && !files.iter().any(|(p, _)| p == ".gitignore");
    if ignore && dir.join(".gitignore").exists() {
        return fail(&format!(
            "`{}` exists already, so `hd new` writes nothing",
            dir.join(".gitignore").display()
        ));
    }
    let workspace = std::fs::create_dir_all(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))
        .and_then(|()| workspace_of(&dir));
    let workspace = match workspace {
        Ok(w) => w,
        Err(e) => return fail(&e),
    };
    for (path, text) in &files {
        let full = dir.join(path);
        let written = full
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&full, text));
        if let Err(e) = written {
            return fail(&format!("{}: {e}", full.display()));
        }
    }
    if let Some(links) = &links
        && let Err(error) = links.write(&dir, &files)
    {
        return fail(&error);
    }
    if vcs {
        // cost: one git init per new package, O(path/environment bytes).
        let mut init = Command::new("git");
        init.arg("init")
            .arg("--quiet")
            .current_dir(&dir)
            .stdin(Stdio::null());
        // cost: the same one git start; wait occurs outside the lock.
        let init =
            hd_base::process::synchronized(|| init.spawn()).and_then(|mut child| child.wait());
        if !init.is_ok_and(|s| s.success()) {
            return fail(&format!(
                "`git init` failed in {}; pass `--vcs none` to skip it",
                dir.display()
            ));
        }
    }
    if ignore && let Err(e) = std::fs::write(dir.join(".gitignore"), "/build/\n") {
        return fail(&format!("{}: {e}", dir.join(".gitignore").display()));
    }
    // `cli.new.workspace-member`.
    if let Some((manifest, text)) = workspace
        && let Err(e) = std::fs::write(&manifest, text)
    {
        return fail(&format!("{}: {e}", manifest.display()));
    }
    let what = match (&from, kind) {
        (Some(_), _) => "package",
        (None, Kind::App) => "application package",
        (None, Kind::Lib) => "library package",
    };
    let from = from.map_or_else(String::new, |shown| format!(" from {shown}"));
    println!("created {what} `{name}` in {}{from}", dir.display());
    ExitCode::SUCCESS
}

/// The workspace manifest above `dir`, with `dir` added to its members, or
/// `None` when no workspace manifest lies above it or `dir` is listed in
/// its `exclude`.
fn workspace_of(dir: &Path) -> Result<Option<(PathBuf, String)>, String> {
    let Some(parent) = dir.parent() else {
        return Ok(None);
    };
    let Some((root, _)) = disk::workspace_root(parent) else {
        return Ok(None);
    };
    let full = hd_run::canonicalize(dir).map_err(|e| e.to_string())?;
    let rel = full
        .strip_prefix(&root)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .replace('\\', "/");
    let manifest = root.join("hd.toml");
    let text =
        std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let excluded = hd_project::parse_manifest(&text)
        .ok()
        .and_then(|m| m.workspace)
        .is_some_and(|w| w.exclude.iter().any(|x| x.trim_end_matches('/') == rel));
    if excluded {
        return Ok(None);
    }
    Ok(hd_project::edit::add_member(&text, &rel).map(|t| (manifest, t)))
}

#[cfg(test)]
mod tests {
    use super::{Kind, options};
    use std::ffi::OsString;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn template_flag_forms_agree() {
        for words in [
            &["-t", "acme/starter@1.0.0", "app"][..],
            &["--template", "acme/starter@1.0.0", "app"],
            &["--template=acme/starter@1.0.0", "app"],
            &["app", "-t", "acme/starter@1.0.0"],
        ] {
            let o = options(&args(words)).unwrap_or_else(|e| panic!("{words:?}: {e}"));
            assert_eq!(
                o.template.as_deref(),
                Some("acme/starter@1.0.0"),
                "{words:?}"
            );
            assert_eq!(o.path.as_deref(), Some(std::path::Path::new("app")));
            assert!(o.kind.is_none() && !o.pages && o.vcs);
        }
        let o = options(&args(&["-t", "acme/starter", "--vcs", "none"])).expect("vcs none");
        assert!(!o.vcs);
    }

    #[test]
    fn a_template_takes_no_builtin_kind_or_pages() {
        for flag in ["--app", "--lib", "--pages"] {
            let e = options(&args(&["-t", "acme/starter", flag])).err();
            assert!(e.is_some_and(|e| e.contains(flag)), "{flag}");
        }
        assert!(options(&args(&["-t"])).is_err());
        assert!(options(&args(&["-t", "a/b", "--template", "c/d"])).is_err());
        let o = options(&args(&["--lib"])).expect("lib");
        assert!(o.kind == Some(Kind::Lib) && o.template.is_none());
    }
}
