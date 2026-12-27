//! Durable file writes against power loss, not only `kill -9`. A process
//! killed after a write loses nothing the kernel holds: the crash tests
//! beside this one cut the journal and keep the files. Power loss also
//! drops what no sync made durable. So these tests read the order of
//! every sync a run made (`internals::fs::trace`): a write's file, the
//! directories whose entries it changed, and the journal's rows. Power
//! loss at any point keeps exactly what was synced before it. A file
//! call's effect is durable in that model when its syncs come after its
//! intent row and before its result row.
//!
//! Reference: `CrashMonkey` (Mohan et al., OSDI 2018) checks crash
//! consistency from a recorded block order the same way, at the points
//! where a persistence operation returns.

use std::path::PathBuf;

use hd_run::Outcome;
use hd_run::durable::{self, Event};
use hd_run_wasmtime::internals::fs::{Synced, trace};

use super::{RUN, build, fresh, row_ends, run};

/// The source of `effects.hd` under `root`, without the lines `drop`
/// matches. Windows makes a symbolic link only with a privilege a test
/// runner may lack, so there the program makes none.
fn effects_source(root: &std::path::Path, drop: impl Fn(&str) -> bool) -> String {
    include_str!("effects.hd")
        .lines()
        .filter(|line| !(drop(line) || cfg!(windows) && line.contains("symlink!")))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("DIR", &root.to_string_lossy().replace('\\', "/"))
}

/// The program of `effects.hd` under a fresh directory: the directory,
/// resolved, and the program.
fn effects() -> (tempfile::TempDir, PathBuf, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let root = hd_base::path::canonicalize(dir.path()).unwrap();
    let source = effects_source(&root, |_| false);
    (dir, root, build(&source))
}

/// A sync as the test compares it: whether it is a file's, and its path
/// with `/` separators and no verbatim prefix. On Windows the trace holds
/// a path as the program wrote it, `//?/C:/...`, and `canonicalize` gives
/// `\\?\C:\...` for the same directory.
fn shown(synced: &Synced) -> (bool, String) {
    let (file, path) = match synced {
        Synced::File(p) => (true, p),
        Synced::Dir(p) => (false, p),
        Synced::Journal(_) => unreachable!("ruled out: journal syncs split the segments"),
    };
    let path = path.to_string_lossy().replace('\\', "/");
    (file, path.strip_prefix("//?/").unwrap_or(&path).to_owned())
}

#[test]
fn a_durable_file_call_syncs_its_effect_after_its_intent_and_before_its_result() {
    let (_dir, root, wasm) = effects();
    let ((ran, bytes), synced) = trace(|| run(&wasm, fresh(usize::MAX, false)));
    assert_eq!(ran.end, Ok(Outcome::Exit(0)), "{}", ran.err);
    assert_eq!(ran.out, "done\n");
    let journal = durable::read(&bytes, RUN).unwrap();
    let ends = row_ends(&bytes);
    let row_at = |len: usize| ends.iter().position(|&e| e == len).expect("a row's end");
    // Each run of file syncs, with the rows synced before and after it.
    let mut segments = Vec::new();
    let mut before = None;
    let mut files: Vec<Synced> = Vec::new();
    for s in synced {
        match s {
            Synced::Journal(len) => {
                let row = row_at(len);
                if !files.is_empty() {
                    segments.push((before, std::mem::take(&mut files), row));
                }
                before = Some(row);
            }
            s => files.push(s),
        }
    }
    assert!(files.is_empty(), "syncs after the last row: {files:?}");
    let events = journal.events();
    let name = |row: usize| match &events[row] {
        Event::Intent { import, .. } => journal.import(*import).map(|(_, n)| n.to_owned()),
        _ => None,
    };
    let at = |p: &str| -> PathBuf { root.join(p) };
    let file = |p: &str| Synced::File(at(p));
    let dir = |p: &str| Synced::Dir(if p.is_empty() { root.clone() } else { at(p) });
    let segments: Vec<_> = segments
        .into_iter()
        .map(|(before, files, after)| (before, files.iter().map(shown).collect::<Vec<_>>(), after))
        .collect();
    let expected: Vec<(&str, Vec<Synced>)> = vec![
        ("create_dir", vec![dir("")]),
        ("write_text", vec![file("out/a"), dir("out")]),
        ("write_text", vec![file("out/a")]),
        ("append_text", vec![file("out/a")]),
        ("append_text", vec![file("out/b"), dir("out")]),
        ("rename", vec![dir("out"), dir("")]),
        ("hard_link", vec![dir("out")]),
        ("symlink", vec![dir("out")]),
        ("remove_file", vec![dir("out")]),
        ("copy", vec![file("out/k"), dir("out")]),
        ("create_dir_all", vec![dir("x/y"), dir("x"), dir("")]),
        ("remove_dir_all", vec![dir("")]),
        ("create", vec![dir("out")]),
        ("FileWriter.write", vec![file("out/h")]),
    ];
    // Windows syncs no directory (`Place::sync_holder`), so a call that
    // changes only a directory's entries syncs nothing there.
    let expected: Vec<(&str, Vec<(bool, String)>)> = expected
        .into_iter()
        .filter(|(method, _)| !(cfg!(windows) && *method == "symlink"))
        .map(|(method, want)| {
            let want: Vec<_> = want
                .iter()
                .filter(|s| !(cfg!(windows) && matches!(s, Synced::Dir(_))))
                .map(shown)
                .collect();
            (method, want)
        })
        .filter(|(_, want)| !want.is_empty())
        .collect();
    assert_eq!(segments.len(), expected.len(), "{segments:#?} {before:?}");
    for ((before, files, after), (method, want)) in segments.iter().zip(&expected) {
        // The intent is the row synced just before the syncs, and the
        // call's result the row just after them.
        let intent = before.expect("an intent before the syncs");
        assert_eq!(*after, intent + 1, "{method}: {files:?}");
        let called = name(intent).unwrap_or_default();
        assert!(called.contains(method), "{called} is not {method}");
        assert!(
            matches!(&events[*after], Event::Result { op, .. } if op.0 == intent as u64),
            "{method}: row {after} is not the result of row {intent}"
        );
        assert_eq!(files, want, "{method}");
    }
}

#[test]
fn an_ordinary_run_syncs_no_file() {
    let (_dir, _root, wasm) = effects();
    let (ran, synced) = trace(|| super::run_plain(&wasm));
    assert_eq!(ran, "done\n");
    assert_eq!(synced, Vec::<Synced>::new());
}

/// What `root` holds: each path under it, in order, with a file's bytes,
/// a link's target, or nothing for a directory.
fn tree(root: &std::path::Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let shown = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
            let what = if kind.is_symlink() {
                format!("-> {}", std::fs::read_link(&path).unwrap().display())
            } else if kind.is_dir() {
                pending.push(path.clone());
                "dir".to_owned()
            } else {
                String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned()
            };
            found.push((shown, what));
        }
    }
    hd_base::SliceSort::sort_stable(&mut found[..]);
    found
}

/// Empties `root`, for the next run.
fn clear(root: &std::path::Path) {
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if std::fs::symlink_metadata(&path).unwrap().is_dir() {
            std::fs::remove_dir_all(&path).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
    }
}

/// The `kill -9` side: the process stops at a journal row, whole or torn,
/// and every effect it made stays on disk. A resume then leaves the
/// directory as one uninterrupted run does, by the file check of each
/// call in flight: no append doubles, and a rename, link or remove that
/// had landed is not made again.
#[test]
fn a_crash_at_any_row_leaves_the_files_of_an_uninterrupted_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = hd_base::path::canonicalize(dir.path()).unwrap();
    // A handle the crash loses fails on its next use: that case is the
    // lost-file test's, so this program makes no handle.
    let source = effects_source(&root, |line| {
        line.contains("create!") || line.contains("w.write!")
    });
    let wasm = build(&source);
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    let expected = tree(&root);
    let rows = row_ends(&bytes).len();
    for k in 1..rows {
        for torn in [false, true] {
            clear(&root);
            let (_, cut) = run(&wasm, fresh(k, torn));
            let (_, second, _) = super::resume(&wasm, &cut);
            assert_eq!(second.end, Ok(Outcome::Exit(0)), "row {k}: {}", second.err);
            assert_eq!(tree(&root), expected, "row {k}, torn {torn}");
        }
    }
}

/// The temporary directories under the system's temporary root whose
/// names start with `prefix`.
fn temps(prefix: &str) -> Vec<String> {
    hd_testkit::install_rules();
    let root = hd_run::resolve_path(&std::env::temp_dir());
    let mut found: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with(prefix))
        .collect();
    hd_base::SliceSort::sort_stable(&mut found[..]);
    found
}

/// The temporary directory's name the intent of `bytes`' journal
/// recorded for its `create_temp_dir`.
fn recorded_temp(bytes: &[u8]) -> Option<String> {
    use hd_host_abi::wire::{Dec, Wire, types::Path};
    let journal = durable::read(bytes, RUN).unwrap();
    journal.events().iter().find_map(|e| match e {
        Event::Intent {
            import,
            probes: Some(probes),
            ..
        } if journal
            .import(*import)
            .is_some_and(|(_, n)| n.starts_with("create_temp_dir")) =>
        {
            Some(Path::dec(&mut Dec::new(probes)).unwrap().0)
        }
        _ => None,
    })
}

/// A `create_temp_dir` is drawn and recorded before it runs, so a resume
/// at any row makes, or finds, that same directory: the run prints one
/// name, and its close leaves no directory behind, not one per attempt.
#[test]
fn a_crash_at_any_row_keeps_the_temporary_directorys_name() {
    let prefix = format!("hd-durable-{}-", std::process::id());
    let wasm = build(&include_str!("temp-name.hd").replace("PREFIX", &prefix));
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(Some(whole.out.trim_end().to_owned()), recorded_temp(&bytes));
    assert_eq!(temps(&prefix), Vec::<String>::new());
    let rows = row_ends(&bytes).len();
    for k in 1..rows {
        for torn in [false, true] {
            let (first, cut) = run(&wasm, fresh(k, torn));
            let (_, second, _) = super::resume(&wasm, &cut);
            assert_eq!(second.end, Ok(Outcome::Exit(0)), "row {k}: {}", second.err);
            let printed = format!("{}{}", first.out, second.out);
            // A line printed just before the crash may print again
            // (decision: "Console output may repeat its last line").
            let names: std::collections::BTreeSet<&str> = printed.lines().collect();
            assert_eq!(names.len(), 1, "row {k}: {printed}");
            // The name made is the one recorded before the call: the one
            // a resume would find after `kill -9`, which runs no cleanup.
            if let Some(recorded) = recorded_temp(&cut) {
                assert_eq!(names.first().copied(), Some(recorded.as_str()), "row {k}");
            }
            assert_eq!(temps(&prefix), Vec::<String>::new(), "row {k}, torn {torn}");
        }
    }
}
