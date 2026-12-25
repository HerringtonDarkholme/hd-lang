//! The files of the ABI model (#251), which `selfhost/src/host_abi/model.hd`
//! writes from the host call table (`table.hd` beside it) and the source of
//! `lib/std`: the model itself (`host/gen/abi.json`), both hosts' codecs,
//! method descriptors and texts, and the table as this crate reads it. The
//! test fails when the table or std changes and a file does not.
//! `HD_BLESS=1` rewrites them, after `scripts/build-stages.sh` built the
//! changed table.

use std::path::{Path, PathBuf};

use hd_base::SliceSort as _;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every std source, and the chapter that lists the panic categories, each
/// its path in the repository and its text.
fn sources() -> Vec<(String, String)> {
    let mut paths = vec!["spec/lang/06-control-flow.md".to_owned()];
    let mut dirs = vec!["lib/std".to_owned()];
    while let Some(dir) = dirs.pop() {
        // cost: one listing of each folder of std.
        for entry in std::fs::read_dir(root().join(&dir)).expect("lib/std") {
            let entry = entry.expect("an entry");
            let path = format!("{dir}/{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                dirs.push(path);
            } else if entry.path().extension().is_some_and(|e| e == "hd") {
                paths.push(path);
            }
        }
    }
    paths.sort_stable();
    let read = |path: String| {
        let text = std::fs::read_to_string(root().join(&path)).expect("a source");
        // A checkout on Windows may have other line endings.
        (path, text.replace("\r\n", "\n"))
    };
    paths.into_iter().map(read).collect()
}

#[test]
fn the_checked_in_files_match_the_table_and_std() {
    let files = hd_stages::testing::abi_model(&sources()).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(files.len(), 7);
    let bless = std::env::var_os("HD_BLESS").is_some();
    let mut stale = Vec::new();
    for (path, want) in files {
        let file = root().join(&path);
        if std::fs::read_to_string(&file).is_ok_and(|have| have == want) {
            continue;
        }
        if bless {
            std::fs::write(&file, want).expect("write a generated file");
        } else {
            stale.push(path);
        }
    }
    assert!(
        stale.is_empty(),
        "{} stale: rerun with HD_BLESS=1 and check in the result",
        stale.join(", ")
    );
}
