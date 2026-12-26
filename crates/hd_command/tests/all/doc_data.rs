//! The data file `hd doc` writes beside each page (#3318): the facts of
//! the code the page shows, keyed by that code's text. The files for the
//! approved pages' sources are checked in under
//! `crates/hd_command/doc-ui/data/expected`; `HD_BLESS=1` rewrites them. Each is
//! compared as JSON, so the writer's spacing is free.

use std::path::Path;

use hd_testkit::Scratch;
use serde_json::Value;

use crate::hd_cached;

const EXPECTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/doc-ui/data/expected");

/// The approved std item pages.
const STD_PAGES: &[&str] = &[
    "cmp/fn.min",
    "cmp/trait.Ord",
    "cmp/enum.Ordering",
    "collections/struct.List",
    "iter/trait.Iterator",
    "meta/type.Field",
];

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// `blockKey` of `ui/src/data.ts`: FNV-1a over UTF-16 units.
fn block_key(text: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in text.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// The text content of each `code` element of an HTML page.
fn code_texts(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find("<code") {
        let body = &rest[open..];
        let Some(start) = body.find('>') else { break };
        let Some(end) = body.find("</code>") else {
            break;
        };
        let inner = &body[start + 1..end];
        let mut text = String::new();
        let mut in_tag = false;
        for c in inner.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        out.push(
            text.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&"),
        );
        rest = &body[end + "</code>".len()..];
    }
    out
}

/// Checks each page's data file: every key is the text of a `code`
/// element on the page, and the file equals the expected one, or is
/// written there under `HD_BLESS`.
fn expect(out: &Path, group: &str, pages: &[&str]) {
    let bless = std::env::var_os("HD_BLESS").is_some();
    for page in pages {
        let got = json(&out.join(format!("data/{page}.json")));
        let html = std::fs::read_to_string(out.join(format!("{page}.html"))).expect("page");
        let keys: Vec<String> = code_texts(&html).iter().map(|t| block_key(t)).collect();
        for key in got["code"].as_object().expect("code").keys() {
            assert!(keys.contains(key), "{page}: {key} keys no code on the page");
        }
        let want = Path::new(EXPECTED).join(group).join(format!("{page}.json"));
        if bless {
            std::fs::create_dir_all(want.parent().expect("parent")).expect("mkdir");
            std::fs::write(&want, by_block(&got)).expect("write");
            continue;
        }
        let approved = json(&want);
        assert!(
            approved == got,
            "data/{page}.json differs from {}; rerun with HD_BLESS=1 and review the diff\n{}",
            want.display(),
            first_difference(&approved, &got)
        );
    }
}

/// The first entry that two data files do not share, and how many differ.
fn first_difference(approved: &Value, got: &Value) -> String {
    let empty = Value::Null;
    let mut differing = Vec::new();
    for (name, value) in approved.as_object().expect("object") {
        if name != "code" && got[name] != *value {
            differing.push((name.as_str(), value, &got[name]));
        }
    }
    let (a, b) = (&approved["code"], &got["code"]);
    let (a, b) = (a.as_object().expect("code"), b.as_object().expect("code"));
    for key in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
        if a.get(key) != b.get(key) {
            differing.push((
                key.as_str(),
                a.get(key).unwrap_or(&empty),
                b.get(key).unwrap_or(&empty),
            ));
        }
    }
    match differing.first() {
        Some((key, want, got)) => format!(
            "{} entries differ, first {key}\napproved: {want}\ngot:      {got}",
            differing.len()
        ),
        None => "an entry that the approved file lacks".to_owned(),
    }
}

/// A data file with one code block a line, so a change reads as a diff
/// of the blocks it touches.
fn by_block(data: &Value) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("{\n");
    for (key, value) in data.as_object().expect("object") {
        if key == "code" {
            continue;
        }
        let _ = writeln!(out, "  {}: {value},", Value::from(key.as_str()));
    }
    out.push_str("  \"code\": {");
    let code = data["code"].as_object().expect("code");
    for (i, (key, block)) in code.iter().enumerate() {
        let comma = if i + 1 < code.len() { "," } else { "" };
        let _ = write!(out, "\n    {}: {block}{comma}", Value::from(key.as_str()));
    }
    out.push_str(if code.is_empty() {
        "}\n}\n"
    } else {
        "\n  }\n}\n"
    });
    out
}

/// The bytes of every file below `dir`.
fn bytes_below(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            let entry = entry.expect("entry");
            if entry.file_type().expect("type").is_dir() {
                bytes_below(&entry.path())
            } else {
                entry.metadata().expect("metadata").len()
            }
        })
        .sum()
}

/// std's page data and search index together stay under the first bound,
/// and the search index alone under the second, each about 20% above its
/// size when measured (#3318): 2.59 MB in all, 1.19 MB of it the index
/// (646 KB and 221 KB gzipped, file by file), for 3014 symbols and 903
/// implementations. The examples' facts are 0.46 MB of the page data.
const STD_DATA_BUDGET: (u64, u64) = (3_100_000, 1_450_000);

/// Asserts every symbol a shown block links to has a record in the search
/// shards: a reader previews every target it is given.
fn every_target_has_a_preview(data: &Path) {
    fn pages(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                if !path.ends_with("search") {
                    pages(&path, out);
                }
            } else {
                out.push(path);
            }
        }
    }
    let mut known = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(data.join("search")).expect("read search") {
        let path = entry.expect("entry").path();
        if !path.ends_with("index.json")
            && let Value::Object(shard) = json(&path)
        {
            known.extend(shard.into_iter().map(|(id, _)| id));
        }
    }
    let mut files = Vec::new();
    pages(data, &mut files);
    let mut missing = std::collections::BTreeSet::new();
    for file in files {
        let page = json(&file);
        let blocks = page["code"].as_object().expect("code");
        for block in blocks.values() {
            for token in block["t"].as_array().into_iter().flatten() {
                if let Some(id) = token[2].as_str()
                    && !known.contains(id)
                {
                    missing.insert(id.to_owned());
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "targets with no shard record: {missing:?}"
    );
}

#[test]
fn std_page_data_matches_the_approved_pages_and_stays_small() {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-data-std");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-data-std-cache");
    let out = hd_cached(&root, &cache, &["doc", "--std", "--out", "site"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    expect(&root.join("site"), "std", STD_PAGES);
    // The same from a cache that holds each example's check.
    let out = hd_cached(&root, &cache, &["doc", "--std", "--out", "again"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    expect(&root.join("again"), "std", STD_PAGES);
    let data = root.join("site/data");
    every_target_has_a_preview(&data);
    let (all, search) = (bytes_below(&data), bytes_below(&data.join("search")));
    assert!(all < STD_DATA_BUDGET.0, "std data is {all} bytes");
    assert!(
        search < STD_DATA_BUDGET.1,
        "std search index is {search} bytes"
    );
}

/// A package with the twin-impls fixture's module and a module whose
/// example borrows from one place and from two, in a scratch directory
/// of its own per test.
fn shapes(name: &str) -> (Scratch, Scratch) {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), &format!("{name}-cache"));
    for (path, text) in [
        ("hd.toml", "[package]\nname = \"shapes\"\n"),
        (
            "src/lib.hd",
            include_str!("../command/programs/doc_data/lib.hd"),
        ),
        (
            "src/borrow.hd",
            include_str!("../command/programs/doc_data/borrow.hd"),
        ),
    ] {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().expect("parent")).expect("mkdir");
        std::fs::write(at, text).expect("write");
    }
    (root, cache)
}

#[test]
fn package_page_data_matches_the_twin_impls_fixture() {
    let (root, cache) = shapes("hd-doc-data-shapes");
    let out = hd_cached(&root, &cache, &["doc"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    expect(&root.join("build/doc"), "fixtures", &["pkg/struct.Path"]);
}

/// The example block holding the local `name`, and that local's binding.
fn local<'v>(page: &'v Value, name: &str) -> (&'v str, &'v Value) {
    page["code"]
        .as_object()
        .expect("code")
        .iter()
        .find_map(|(key, block)| {
            let b = block["b"]
                .as_array()?
                .iter()
                .find(|b| b["n"] == name && b["k"] == "local")?;
            Some((key.as_str(), b))
        })
        .unwrap_or_else(|| panic!("no local `{name}` in {page}"))
}

/// The example of the borrow fixture as the page keys it: its whole code.
fn shown_example(key: &str) -> String {
    let source = include_str!("../command/programs/doc_data/borrow.hd");
    let code: Vec<&str> = source
        .lines()
        .skip_while(|l| !l.starts_with("## ```hd"))
        .skip(1)
        .take_while(|l| !l.starts_with("## ```"))
        .map(|l| l.strip_prefix("## ").unwrap_or(l.trim_start_matches('#')))
        .collect();
    let text = code.join("\n");
    assert_eq!(
        block_key(&text),
        key,
        "the example's block is its whole code"
    );
    text
}

// A module checked in this run also tells what its names stand for, which hid
// that its stored bodies said nothing of `x` in `&x`: the page of a second run
// named fewer locals.
#[test]
fn a_page_made_from_a_full_cache_names_the_same_locals() {
    let (root, cache) = shapes("hd-doc-data-warm");
    let page = || {
        let out = hd_cached(&root, &cache, &["doc"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        json(&root.join("build/doc/data/borrow/fn.pick.json"))
    };
    let fresh = page();
    let stored = page();
    assert!(fresh == stored, "{}", first_difference(&fresh, &stored));
}

#[test]
fn a_borrow_source_appears_only_where_the_checker_establishes_it() {
    let (root, cache) = shapes("hd-doc-data-borrow");
    let out = hd_cached(&root, &cache, &["doc"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let page = json(&root.join("build/doc/data/borrow/fn.pick.json"));
    // `larger` may come from `x` or `y`: no source.
    let (_, larger) = local(&page, "larger");
    assert_eq!(larger["t"], "&i32", "{larger}");
    assert!(larger.get("f").is_none(), "{larger}");
    let (_, x) = local(&page, "x");
    assert!(x.get("f").is_none(), "{x}");
    // `first` and `whole` borrow from `points`, in the shown text.
    for name in ["first", "whole"] {
        let (key, b) = local(&page, name);
        let f = b["f"].as_array().unwrap_or_else(|| panic!("{name}: {b}"));
        let shown: Vec<u16> = shown_example(key).encode_utf16().collect();
        let (lo, hi) = (
            usize::try_from(f[0].as_u64().expect("lo")).expect("lo"),
            usize::try_from(f[1].as_u64().expect("hi")).expect("hi"),
        );
        assert_eq!(
            String::from_utf16_lossy(&shown[lo..hi]),
            "points",
            "{name}: {b}"
        );
    }
}
