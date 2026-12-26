//! The client of the package stage, against the embedded stage on Node. The
//! rules are tested where they are (`selfhost/src/project`,
//! `selfhost/src/deps`), and the commands with git in
//! `hd_command/tests/all/deps.rs`; here, that a job reaches the stage, its
//! answer comes back, and a kept answer holds only while what it read does.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_deps::{Edits, Mode, Program, Remote, Sum};
use hd_diag::Code;
use hd_project::{CAPABILITY_KEYS, Grant};
use hd_stages::{Front, Given};
use hd_testkit::Scratch;

/// The instances started so far, by the one test that counts them.
static STARTED: AtomicUsize = AtomicUsize::new(0);

fn install() {
    /// An instance that is counted by its settings: the one of the jobs
    /// about texts, which names no cache, is shared by the tests.
    struct Counted(Box<dyn Front>);
    impl Front for Counted {
        fn run(
            &mut self,
            job: Vec<u8>,
            given: Given,
            serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<Given, String> {
            if job.starts_with(br#"{"cache":""#) && !job.starts_with(br#"{"cache":"","#) {
                STARTED.fetch_add(1, Ordering::SeqCst);
            }
            self.0.run(job, given, serve)
        }
    }
    fn start() -> Result<Box<dyn Front>, String> {
        Ok(Box::new(Counted(hd_stages::testing::packages()?)))
    }
    hd_deps::install(|| hd_deps::Setup {
        start,
        key: hd_base::Hash128(0),
        toolchain: "1.2.0",
        target: "x86_64-unknown-linux-gnu",
        download: None,
        kept: Some(|| {
            static ROOT: OnceLock<Scratch> = OnceLock::new();
            let root = ROOT.get_or_init(|| temp("answers"));
            Box::new(hd_cache::DiskStore::new(root.to_path_buf()))
        }),
    });
}

fn temp(name: &str) -> Scratch {
    Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), &format!("hd-deps-{name}"))
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

#[test]
fn a_manifest_comes_with_the_rules_it_breaks() {
    install();
    let read = hd_deps::parse_manifest(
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
    assert_eq!((name.code, name.line), (Code::InvalidManifest, 2));
    let codes: Vec<_> = read.problems.iter().map(|p| (p.code, p.line)).collect();
    assert!(codes.contains(&(Code::ToolchainTooOld, 3)), "{codes:?}");
    let error = hd_deps::parse_manifest("a = 1\nb = \n").expect_err("no value");
    assert_eq!(error.line, 2);
}

/// The keys the driver reads are those the stage allows.
#[test]
fn every_capability_key_is_one_of_the_stage() {
    install();
    for key in CAPABILITY_KEYS {
        assert_eq!(hd_deps::grant_problem(key, &Grant::All), None);
    }
    let none = hd_deps::grant_problem("Nope", &Grant::All).expect("no such trait");
    let named = none.split_once("one of ").expect("it lists them").1;
    assert_eq!(named, CAPABILITY_KEYS.join(", "));
}

#[test]
fn a_sum_is_read_and_written() {
    install();
    let hash = format!("h1:{}=", "A".repeat(43));
    let text =
        format!("github.com/acme/json@1.0.0 {hash}\ngithub.com/acme/json@1.0.0/hd.toml {hash}\n");
    let sum = Sum::parse(&text).expect("it reads");
    assert_eq!(sum.entries.len(), 2);
    assert_eq!(sum.text().as_deref(), Ok(text.as_str()));
    let error = Sum::parse("github.com/acme/json@1.0.0\n").expect_err("no hash");
    assert_eq!(error.line, 1);
}

/// A program that a job only read is not loaded again while what it read is
/// as it was, and is when a manifest changes.
#[test]
fn a_kept_program_holds_while_its_files_do() {
    install();
    let root = temp("kept");
    write(
        &root,
        "app/hd.toml",
        "[package]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n",
    );
    write(&root, "lib/hd.toml", "[package]\nname = \"lib\"\n");
    let app = root.join("app");
    // Each command has a `Remote` of its own.
    let load = |edited: Option<&str>| {
        let directory = hd_base::path::canonicalize(&app).expect("it is there");
        let edited = edited.map(|text| Edits {
            directory: directory.to_str().expect("UTF-8"),
            text,
        });
        let loaded = Remote::new(root.join("cache"))
            .load(&[&app], edited, Mode::Verify)
            .expect("the stage answers");
        let names: Vec<_> = loaded.files.iter().map(|f| f.name.clone()).collect();
        let [program]: [Result<Program, String>; 1] =
            loaded.programs.try_into().expect("one package");
        (names, program.expect("a program"))
    };
    let started = || STARTED.load(Ordering::SeqCst);
    let before = started();
    let first = load(None);
    assert_eq!(first.1.requires, [("lib".to_owned(), 1)]);
    assert_eq!(first.0, ["app", "lib"]);
    assert_eq!(started(), before + 1);
    assert_eq!(load(None), first);
    assert_eq!(started(), before + 1, "nothing changed");
    write(&root, "lib/hd.toml", "[package]\nname = \"other\"\n");
    assert_eq!(load(None).0, ["app", "other"]);
    assert_eq!(started(), before + 2, "a manifest changed");
    // `app` alone, as a command is about to write it.
    assert_eq!(load(Some("[package]\nname = \"app\"\n")).0, ["app"]);
    assert_eq!(started(), before + 3);
}

/// The stage's failure is the command's error, and the next job has an
/// instance of its own.
#[cfg(unix)]
#[test]
fn a_path_that_is_not_text_is_refused() {
    use std::os::unix::ffi::OsStringExt as _;
    install();
    let path = std::path::PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', 0xff]));
    let error = hd_deps::package_version(&path).expect_err("no text");
    assert!(error.ends_with("its path is not UTF-8"), "{error}");
    let sum = Sum {
        entries: BTreeMap::new(),
    };
    assert_eq!(sum.text().as_deref(), Ok(""));
}
