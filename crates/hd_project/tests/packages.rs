//! The packages stage of Rust tests, on Node. The rules are tested where they
//! are (`selfhost/src/project`, `selfhost/src/deps`); here, that a job reaches
//! the stage and its answer comes back.

use std::path::Path;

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
    let error = hd_project::deps::load(&[&path]).expect_err("no text");
    assert!(error.ends_with("its path is not UTF-8"), "{error}");
}
