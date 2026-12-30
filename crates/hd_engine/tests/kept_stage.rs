//! The code of the engine's own stage in a file (`hd_engine::keep_stage`): a
//! process leaves it there, the next takes it, and a cut one is made again. A
//! process loads the stage once, so each step is a process of this test.

use std::path::PathBuf;
use std::process::Command;

use hd_engine::{Engine, Instance, Module, StageFiles, Store};

/// The folder that a step works in, and what says that it is one.
const FOLDER: &str = "HD_TEST_KEPT_STAGE";

/// A module whose function `f` gives six times its number.
const TIMES_SIX: &[u8] = b"\0asm\x01\0\0\0\
    \x01\x06\x01\x60\x01\x7F\x01\x7F\
    \x03\x02\x01\0\
    \x07\x05\x01\x01f\0\0\
    \x0A\x09\x01\x07\0\x20\0\x41\x06\x6C\x0B";

fn folder() -> Option<PathBuf> {
    std::env::var_os(FOLDER).map(PathBuf::from)
}

#[test]
fn a_process_takes_the_stage_that_the_one_before_kept() {
    if let Some(dir) = folder() {
        return step(&dir);
    }
    let dir = tempfile::tempdir().expect("a folder");
    let run = || {
        let test = std::env::current_exe().expect("this test");
        let ran = Command::new(test)
            .args([
                "--exact",
                "a_process_takes_the_stage_that_the_one_before_kept",
            ])
            .env(FOLDER, dir.path())
            .status();
        assert!(ran.expect("the step runs").success());
        let files = std::fs::read_dir(dir.path()).expect("the folder");
        let files: Vec<PathBuf> = files.map(|file| file.expect("a file").path()).collect();
        let kept = std::fs::read(dir.path().join("kept")).unwrap_or_default();
        let _ = std::fs::remove_file(dir.path().join("kept"));
        (files, !kept.is_empty())
    };
    let (files, kept) = run();
    assert!(kept, "the first process keeps the stage");
    let image = files.iter().find(|file| file.extension().is_some());
    let image = image.expect("the stage's file");
    let whole = std::fs::read(image).expect("the stage's code");
    assert!(!run().1, "the second takes it");
    std::fs::write(image, &whole[..whole.len() / 2]).expect("a cut file");
    assert!(run().1, "a cut file is made again");
    assert_eq!(std::fs::read(image).expect("the stage's code"), whole);
}

fn step(dir: &std::path::Path) {
    hd_engine::keep_stage(StageFiles {
        find: |name| Some(folder()?.join(name)).filter(|path| path.is_file()),
        keep: |name, image| {
            let dir = folder().expect("the folder");
            std::fs::write(dir.join(name), image).expect("the stage's file");
            std::fs::write(dir.join("kept"), name).expect("a mark");
        },
    });
    let engine = Engine::default();
    let module = Module::new(&engine, TIMES_SIX).expect("module");
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).expect("instance");
    let f = instance
        .get_typed_func::<i32, i32>(&mut store, "f")
        .expect("f");
    assert_eq!(f.call(&mut store, 7).expect("it runs"), 42);
    let (name, image) = hd_engine::stage_image().expect("the stage's code");
    assert_eq!(std::fs::read(dir.join(name)).expect("its file"), image);
}
