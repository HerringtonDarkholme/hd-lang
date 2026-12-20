//! The data file `hd doc` writes beside each page (#3318): the facts of
//! the code the page shows, keyed by that code's text. The files for the
//! approved pages' sources are checked in under
//! `crates/hd_doc/ui/data/expected`; `HD_BLESS=1` rewrites them. Each is
//! compared as JSON, so the writer's spacing is free.

use std::path::Path;

use hd_testkit::Scratch;
use serde_json::Value;

use crate::hd_cached;

const EXPECTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../hd_doc/ui/data/expected");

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
        assert!(
            json(&want) == got,
            "data/{page}.json differs from {}; rerun with HD_BLESS=1 and review the diff",
            want.display()
        );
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

#[test]
fn std_page_data_matches_the_approved_pages() {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-data-std");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-data-std-cache");
    let out = hd_cached(&root, &cache, &["doc", "--std", "--out", "site"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    expect(&root.join("site"), "std", STD_PAGES);
}

#[test]
fn package_page_data_matches_the_twin_impls_fixture() {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-doc-data-shapes");
    let cache = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-doc-data-shapes-cache");
    for (path, text) in [
        ("hd.toml", "[package]\nname = \"shapes\"\n"),
        ("src/lib.hd", include_str!("programs/doc_data/lib.hd")),
    ] {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().expect("parent")).expect("mkdir");
        std::fs::write(at, text).expect("write");
    }
    let out = hd_cached(&root, &cache, &["doc"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    expect(&root.join("build/doc"), "fixtures", &["pkg/struct.Path"]);
}
