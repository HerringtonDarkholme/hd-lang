//! The packages stage of Rust tests, on Node. The rules are tested where they
//! are (`selfhost/src/project`, `selfhost/src/deps`); here, that a job reaches
//! the stage and its answer comes back.

use std::path::Path;

use hd_project::{CAPABILITY_KEYS, Grant};
use hd_testkit::Scratch;

fn install() {
    hd_project::deps::install(hd_stages::testing::packages);
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

#[test]
fn a_manifest_comes_with_the_rules_it_breaks() {
    install();
    let read = hd_project::deps::parse_manifest(
        "[package]\nname = \"std\"\nhd = \"9.0.0\"\n[capabilities]\nFsRead = [\"data/\"]\nNope = true\n[lint]\ndeny = [\"a\"]\n",
    )
    .expect("it parses");
    assert_eq!(read.manifest.name, "std");
    assert_eq!(read.manifest.capabilities[1].key, "Nope");
    assert_eq!(
        read.capabilities,
        [("FsRead".to_owned(), Grant::Scopes(vec!["data/".to_owned()]))]
    );
    let lint = read.manifest.lint.expect("a lint table");
    assert_eq!(lint.deny.expect("deny").names, Some(vec!["a".to_owned()]));
    let name = read.name_problem.expect("std is reserved");
    assert_eq!((name.code.as_str(), name.line), ("invalid-manifest", 2));
    let codes: Vec<_> = read
        .problems
        .iter()
        .map(|p| (p.code.as_str(), p.line))
        .collect();
    assert!(codes.contains(&("toolchain-too-old", 3)), "{codes:?}");
    let error = hd_project::deps::parse_manifest("a = 1\nb = \n").expect_err("no value");
    assert_eq!(error.line, 2);
}

/// The keys the driver reads are those the stage allows.
#[test]
fn every_capability_key_is_one_of_the_stage() {
    install();
    let mut text = "[package]\nname = \"a\"\n[capabilities]\n".to_owned();
    for key in CAPABILITY_KEYS {
        text.push_str(key);
        text.push_str(" = true\n");
    }
    let read = |text: &str| hd_project::deps::parse_manifest(text).expect("it parses");
    assert_eq!(read(&text).problems, []);
    let none = read(&(text + "Nope = true\n")).problems.remove(0).message;
    let named = none.split_once("one of ").expect("it lists them").1;
    assert_eq!(named, CAPABILITY_KEYS.join(", "));
}

#[test]
fn a_package_comes_with_those_it_reaches() {
    install();
    let root = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "hd-deps-reached");
    let app = "[package]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n";
    write(&root, "app/hd.toml", app);
    write(&root, "app/src/main.hd", "pub fn main() -> void: pass\n");
    write(&root, "lib/hd.toml", "[package]\nname = \"lib\"\n");
    let loaded =
        hd_project::deps::load(&[&root.join("app"), &root.join("none")]).expect("an answer");
    let names: Vec<_> = loaded.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["app", "lib"]);
    assert_eq!(loaded.files[0].files, ["src/main.hd"]);
    let program = loaded.programs[0].as_ref().expect("a program");
    assert_eq!(program.requires, [("lib".to_owned(), 1)]);
    assert!(loaded.programs[1].is_err(), "{:?}", loaded.programs[1]);
}

/// A path that is no text is the caller's error.
#[cfg(unix)]
#[test]
fn a_path_that_is_not_text_is_refused() {
    use std::os::unix::ffi::OsStringExt as _;
    install();
    let path = std::path::PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', 0xff]));
    let error = hd_project::deps::targets(&path, &[]).expect_err("no text");
    assert!(error.ends_with("its path is not UTF-8"), "{error}");
}
