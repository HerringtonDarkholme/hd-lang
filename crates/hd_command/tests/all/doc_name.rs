//! `hd doc NAME` with a path dependency (`cli.doc.name.dependency`):
//! `dep.KEY.item` finds the dependency's `pub` items only, prints to
//! standard output, and writes no file.

use std::path::Path;

use hd_project::SourceSet as _;
use hd_testkit::Scratch;

use crate::hd_cached;

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().expect("parent")).expect("mkdir");
        std::fs::write(at, text).expect("write");
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn a_dependency_name_finds_only_its_pub_items() {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-name-dep");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-name-dep-cache");
    write(
        &root,
        &[
            (
                "hd.toml",
                "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n\n[dependencies]\nmoney = { path = \"money\" }\ncash-box = { path = \"cash\" }\n",
            ),
            (
                "src/main.hd",
                include_str!("programs/doc_name/a_dependency_name_finds_only_its_pub_items.hd"),
            ),
            (
                "money/hd.toml",
                "[package]\nname = \"money\"\n\n[capabilities]\nConsole = true\n",
            ),
            ("cash/hd.toml", "[package]\nname = \"cash\"\n"),
            (
                "cash/src/lib.hd",
                include_str!("programs/doc_name/a_dependency_name_finds_only_its_pub_items_2.hd"),
            ),
            (
                "money/src/lib.hd",
                include_str!("programs/doc_name/a_dependency_name_finds_only_its_pub_items_3.hd"),
            ),
        ],
    );
    let out = hd_cached(&root, &cache, &["doc", "--out", "site", "dep.money.cents"]);
    assert_eq!(
        text(&out.stdout),
        include_str!("programs/doc_name/a_dependency_name_finds_only_its_pub_items_4.hd"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(0));
    plain(&text(&out.stdout));
    assert!(!root.join("site").exists());
    // A hyphenated key is named as source writes it, with an underscore.
    let out = hd_cached(&root, &cache, &["doc", "dep.cash_box.coins"]);
    assert!(
        text(&out.stdout).starts_with("## `coins`\n"),
        "{}",
        text(&out.stderr)
    );
    let deps = hd_cached(&root, &cache, &["doc", "dep"]);
    assert!(
        text(&deps.stdout).contains("dep.money  local  Money helpers."),
        "{deps:?}"
    );
    assert!(text(&deps.stdout).contains("dep.cash_box  local"));
    let module = hd_cached(&root, &cache, &["doc", "dep.money"]);
    assert!(
        text(&module.stdout).contains("dep.money.cents  pub fn cents"),
        "{module:?}"
    );
    let out = hd_cached(&root, &cache, &["doc", "dep.money.pkg"]);
    assert_eq!(module.stdout, out.stdout);
    assert!(
        text(&out.stdout).starts_with("# Module `dep.money`\n"),
        "{}",
        text(&out.stderr)
    );
    // A private item is not found, even with `--private`, which applies to
    // the package only (`cli.doc.private-modules`).
    for args in [
        &["doc", "dep.money.helper"][..],
        &["doc", "--private", "dep.money.helper"][..],
        &["doc", "dep.nope.cents"][..],
    ] {
        let out = hd_cached(&root, &cache, args);
        assert_eq!(out.status.code(), Some(101), "{args:?}");
        assert_eq!(text(&out.stdout), "", "{args:?}");
        assert!(text(&out.stderr).contains("no documented item"), "{args:?}");
    }
    let out = hd_cached(&root, &cache, &["doc", "dep.money.cent"]);
    assert!(
        text(&out.stderr).contains("candidates: dep.money.cents"),
        "{}",
        text(&out.stderr)
    );
    let out = hd_cached(&root, &cache, &["doc", "dep.nope.cents"]);
    assert!(
        text(&out.stderr).contains("dep.cash_box"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_std_name_prints_the_lib_std_declaration() {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-name-std");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-name-std-cache");
    write(
        &root,
        &[
            (
                "hd.toml",
                "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n",
            ),
            ("src/lib.hd", "pub fn one() -> i32: 1\n"),
        ],
    );
    let out = hd_cached(&root, &cache, &["doc", "std.text.split"]);
    assert!(text(&out.stdout).contains(
        include_str!("programs/doc_name/a_std_name_prints_the_lib_std_declaration.hd").trim()
    ));
    let out = hd_cached(&root, &cache, &["doc", "std.text.pad_start"]);
    assert!(text(&out.stdout).contains("Adds `fill` characters at the start"));
    let out = hd_cached(&root, &cache, &["doc", "--all", "std.text"]);
    let page = text(&out.stdout);
    assert!(page.starts_with("# Module `std.text`\n"), "{page}");
    assert!(
        page.contains("## `process_escapes`")
            && page.contains("### `string.split`\n\n```hd\npub fn split("),
        "{page}"
    );
    assert!(page.contains("parse[T < Parse](self)"));
    assert!(page.contains("https://example.com"));
    plain(&page);
    let collections = hd_cached(&root, &cache, &["doc", "std.collections"]);
    assert!(text(&collections.stdout).contains("`std.collections.List`"));
    // `--all` prints the page `hd doc --std` writes, ending in one newline.
    let out = hd_cached(&root, &cache, &["doc", "--all", "std.collections"]);
    assert!(out.status.success());
    let site = hd_cached(&root, &cache, &["doc", "--std"]);
    let line = text(&site.stdout);
    let index = line
        .trim()
        .strip_prefix("std documentation: ")
        .expect("labelled");
    let dir = Path::new(index).parent().expect("index.html's directory");
    let written = std::fs::read_to_string(dir.join("collections.md"));
    let written = written.expect("collections.md");
    assert_eq!(text(&out.stdout), format!("{}\n", written.trim_end()));
    plain(&text(&out.stdout));
    let out = hd_cached(&root, &cache, &["doc", "--all", "std.collections.List"]);
    assert!(text(&out.stdout).starts_with("## `List`\n"));
    assert!(text(&out.stdout).contains("- `impl Eq for List[T]`"));
    assert!(!text(&out.stdout).contains("## `ListIter`"));
    // A module the std page set has no page for gets one from its source.
    let out = hd_cached(&root, &cache, &["doc", "--all", "std.collections.list"]);
    assert!(out.status.success());
    assert!(text(&out.stdout).starts_with("# Module `std.collections.list`\n"));
    plain(&text(&out.stdout));
    let out = hd_cached(&root, &cache, &["doc", "std.text.splt"]);
    assert_eq!(out.status.code(), Some(101));
    assert_eq!(text(&out.stdout), "");
    assert!(text(&out.stderr).contains("no documented item"));
    assert!(text(&out.stderr).contains("std.text.string.split"));
    // A name near nothing gets no candidates, as rustc suggests none.
    let out = hd_cached(&root, &cache, &["doc", "std.text.nope"]);
    assert_eq!(out.status.code(), Some(101));
    assert!(!text(&out.stderr).contains("candidates"));
}

#[test]
fn std_pages_ignore_the_project_and_reuse_the_versioned_cache()
-> Result<(), Box<dyn std::error::Error>> {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-std-root");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-std-cache");
    write(&root, &[("hd.toml", "not a valid project")]);
    let generate = || hd_cached(&root, &cache, &["doc", "--std", "--format", "json"]);
    let first = generate();
    assert!(first.status.success(), "{}", text(&first.stdout));
    let row: serde_json::Value = serde_json::from_slice(
        first
            .stdout
            .split(|b| *b == b'\n')
            .next()
            .ok_or("missing output")?,
    )?;
    let dir = Path::new(row["path"].as_str().ok_or("missing path")?);
    assert!(dir.starts_with(cache.join("doc").join(env!("CARGO_PKG_VERSION"))));
    let index = dir.join("index.html");
    let file = std::fs::File::options().write(true).open(&index)?;
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))?;
    let before = file.metadata()?.modified()?;
    drop(file);
    // Text mode labels the entry page, on a cache hit too.
    let cached = hd_cached(&root, &cache, &["doc", "--std"]);
    assert_eq!(
        text(&cached.stdout),
        format!(
            "std documentation: {}\n",
            index
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        )
    );
    let second = generate();
    assert!(second.status.success());
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(before, std::fs::metadata(index)?.modified()?);
    assert!(!root.join("build").exists());
    Ok(())
}

/// `hd doc --std` writes a page for the std modules that a package can
/// import, as the checker decides, and for no other. Each import has its
/// own alias, so repeated child names cannot collide.
#[test]
fn std_pages_match_external_imports() -> Result<(), Box<dyn std::error::Error>> {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-std-imports");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-std-imports-cache");
    let made = hd_cached(&root, &cache, &["doc", "--std", "--out", "site"]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    let paths: Vec<String> = hd_testkit::std_library()
        .list()
        .into_iter()
        .filter(|entry| entry.path != hd_driver::ENTRY_PATH && entry.path != "mod.hd")
        .filter_map(|entry| {
            let path = entry.path.strip_suffix(".hd")?;
            Some(path.strip_suffix("/mod").unwrap_or(path).to_owned())
        })
        .collect();
    let mut imports = String::new();
    for (i, path) in paths.iter().enumerate() {
        use std::fmt::Write as _;
        writeln!(imports, "use std.{} as module{i}", path.replace('/', "."))?;
    }
    write(
        &root,
        &[
            ("hd.toml", "[package]\nname = \"consumer\"\n"),
            ("src/lib.hd", &imports),
        ],
    );
    let checked = hd_cached(&root, &cache, &["check", "--format", "json"]);
    let mut hidden = hd_base::HashSet::default();
    for line in text(&checked.stdout).lines() {
        let row: serde_json::Value = serde_json::from_str(line)?;
        let Some(code) = row["code"].as_str() else {
            continue;
        };
        match code {
            // A runtime module reports std-only-use before its visibility.
            "private-module" | "std-only-use" => {
                hidden.insert(row["line"].as_u64().ok_or("no line")?);
            }
            "unused-import" => {}
            other => panic!("{other}: {line}"),
        }
    }
    assert!(!hidden.is_empty(), "{}", text(&checked.stdout));
    for (line, path) in (1u64..).zip(&paths) {
        assert_eq!(
            root.join("site").join(format!("{path}.html")).exists(),
            !hidden.contains(&line),
            "std.{path}"
        );
    }
    Ok(())
}

pub(super) fn plain(page: &str) {
    for forbidden in [
        "<a ",
        "<h3",
        "<pre",
        "&gt;",
        "`](",
        "](http",
        "Reference: [",
    ] {
        assert!(
            !page.contains(forbidden),
            "{:?}",
            page.lines().find(|line| line.contains(forbidden))
        );
    }
}

#[test]
fn browse_std_without_manifest() {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-nav");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-nav-cache");
    let doc = |name: &str| {
        let out = hd_cached(&root, &cache, &["doc", name]);
        assert!(out.status.success(), "{name} {}", text(&out.stderr));
        text(&out.stdout)
    };
    let directory = doc("std");
    assert!(
        directory
            .lines()
            .any(|l| l.starts_with("std.collections  The collection types"))
    );
    assert!(!directory.contains("std.archive.zip  "));
    let collections = doc("std.collections");
    assert!(collections.contains("std.collections.List  pub struct List[T]"));
    assert!(!collections.contains("std.collections.List.sort  "));
    let list = doc("std.collections.List");
    assert!(list.contains(
        "std.collections.List.sort  pub fn sort(&mut self) -> void  Sorts the list in place"
    ));
    let sort = doc("std.collections.List.sort");
    assert!(sort.contains("xs.sort()") && sort.contains("O(n log n)"));
    assert_eq!(doc("List.sort"), sort);
    assert!(sort.contains("`std.collections.List.sorted`"));
    let full = hd_cached(&root, &cache, &["doc", "--all", "std.collections.List"]);
    assert!(text(&full.stdout).contains("xs.sort()"));
    let ambiguous = doc("new");
    assert!(ambiguous.lines().count() > 1 && ambiguous.contains("std.collections.List.new"));
    let miss = hd_cached(&root, &cache, &["doc", "List.srot"]);
    assert_eq!(miss.status.code(), Some(101));
    assert!(text(&miss.stderr).contains("List.sort"), "{miss:?}");
    for name in ["pkg", "dep"] {
        assert!(!hd_cached(&root, &cache, &["doc", name]).status.success());
    }
}
