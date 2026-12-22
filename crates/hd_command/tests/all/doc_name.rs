//! `hd doc NAME` with a path dependency (`cli.doc.name.dependency`):
//! `dep.KEY.item` finds the dependency's `pub` items only, prints to
//! standard output, and writes no file.

use std::path::Path;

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
    let out = hd_cached(&root, &cache, &["doc", "dep.money.pkg"]);
    assert!(
        text(&out.stdout).starts_with("# Module `pkg`\n"),
        "{}",
        text(&out.stderr)
    );
    // A private item is not found, even with `--private`, which applies to
    // the package only (`cli.doc.private-modules`).
    for args in [
        &["doc", "dep.money.helper"][..],
        &["doc", "--private", "dep.money.helper"][..],
        &["doc", "dep.nope.cents"][..],
        &["doc", "dep.money"][..],
    ] {
        let out = hd_cached(&root, &cache, args);
        assert_eq!(out.status.code(), Some(101), "{args:?}");
        assert_eq!(text(&out.stdout), "", "{args:?}");
        assert!(text(&out.stderr).contains("no documented item"), "{args:?}");
    }
    let out = hd_cached(&root, &cache, &["doc", "dep.money.helper"]);
    assert!(
        text(&out.stderr).contains("candidates: dep.money.pkg, dep.money.cents"),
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
    assert_eq!(
        text(&out.stdout),
        concat!(
            include_str!("programs/doc_name/a_std_name_prints_the_lib_std_declaration.hd"),
            "\n"
        ),
        "{}",
        text(&out.stderr)
    );
    let out = hd_cached(&root, &cache, &["doc", "std.text.pad_start"]);
    assert!(text(&out.stdout).contains("Adds `fill` characters at the start"));
    let out = hd_cached(&root, &cache, &["doc", "std.text"]);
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
    let out = hd_cached(&root, &cache, &["doc", "std.collections.list"]);
    assert!(out.status.success());
    plain(&text(&out.stdout));
    let out = hd_cached(&root, &cache, &["doc", "std.text.nope"]);
    assert_eq!(out.status.code(), Some(101));
    assert_eq!(text(&out.stdout), "");
    assert!(text(&out.stderr).contains("no documented item"));
    assert!(text(&out.stderr).contains("candidates: std.text."));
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
    let cached = hd_cached(&root, &cache, &["doc", "--std"]);
    assert_eq!(text(&cached.stdout).trim(), dir.to_string_lossy());
    let second = generate();
    assert!(second.status.success());
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(before, std::fs::metadata(index)?.modified()?);
    assert!(!root.join("build").exists());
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
