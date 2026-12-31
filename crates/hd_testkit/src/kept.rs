//! What the tests of a checkout make once and every test process reads: CI
//! runs each test of the host crates in a process of its own on macOS, where a
//! `OnceLock` shares nothing.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use hd_base::Hash128;

/// The folder that holds them, which `cargo clean` removes.
pub(crate) const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tests-kept");

/// What `make` gives, from the file that an earlier process of this test
/// binary wrote. The first process makes it, and those that start meanwhile
/// wait for it. A binary that is linked again makes its own, since `make` may
/// run any of its code, and removes the one before; so does one whose compiler
/// stages were built again, which are files beside it. Where the folder takes
/// no file, each process makes its own.
///
/// `name` says what is made: one binary keeps one file of each name.
///
/// cost: one look at the binary and one read of the file; the first process
/// of a binary also runs `make`, writes the file and lists the folder, which
/// holds one file for each name and test binary.
pub(crate) fn kept(name: &str, make: impl FnOnce() -> Vec<u8>) -> Vec<u8> {
    let stages = hd_stages::StageDir::dev();
    let Some((binary, key)) = binary(stages.map_or(&[], |s| s.files())) else {
        return make();
    };
    let dir = Path::new(FOLDER);
    let of_name = format!("{name}-{binary}-");
    let file = dir.join(format!("{of_name}{:032x}", key.0));
    if let Some(found) = read(&file) {
        return found;
    }
    let lock = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::File::create(dir.join(format!("{of_name}lock"))))
        .map(hd_cache::LockFile::from)
        .and_then(|lock| lock.lock().map(|()| lock));
    let Ok(_lock) = lock else {
        return make();
    };
    if let Some(found) = read(&file) {
        return found;
    }
    let contents = make();
    // A test needs the contents, not the file.
    let _ = write(dir, &of_name, &file, &contents);
    contents
}

/// This process's program: its file's name, and what tells its builds, and
/// those of the compiler's `stages`, apart. cost: one hash of their names.
fn binary(stages: &[(String, Hash128)]) -> Option<(String, Hash128)> {
    let path: PathBuf = std::env::current_exe().ok()?;
    let made = path.metadata().ok()?;
    let mut key = hd_base::StableHasher::new("tests-kept-v2");
    key.str(&path.to_string_lossy());
    key.u64(made.len());
    let modified = made.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    key.u64(modified.as_secs());
    key.u32(modified.subsec_nanos());
    key.len(stages.len());
    for (name, hash) in stages {
        key.str(name);
        key.hash(*hash);
    }
    Some((
        path.file_stem()?.to_string_lossy().into_owned(),
        key.finish(),
    ))
}

/// The contents of `file`, when its first bytes are the hash of the rest.
fn read(file: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(file).ok()?;
    let (hash, contents) = bytes.split_at_checked(HASH)?;
    (hash == hd_base::hash128(contents).0.to_le_bytes()).then(|| contents.to_vec())
}

/// The bytes of the hash before a file's contents.
const HASH: usize = 16;

/// Writes `file`, under its name only when it is whole, and removes the other
/// files of `of_name`.
fn write(dir: &Path, of_name: &str, file: &Path, contents: &[u8]) -> std::io::Result<()> {
    // The lock is held, so no other process writes here.
    let new = dir.join(format!("{of_name}new"));
    let hash = hd_base::hash128(contents).0.to_le_bytes();
    std::fs::write(&new, [&hash[..], contents].concat())?;
    std::fs::rename(&new, file)?;
    // cost: one listing when a value is made anew, not when it is read, of a
    // folder with two files for each kept name of each test binary.
    for entry in std::fs::read_dir(dir)? {
        let old = entry?.path();
        let key = (old.file_name()).and_then(|n| n.to_str()?.strip_prefix(of_name));
        if old != file && key.is_some_and(|key| key != "lock") {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::binary;
    use hd_base::Hash128;

    /// The stages are no part of the binary, which stays as it is when they
    /// are built again.
    #[test]
    fn another_build_of_a_stage_has_another_file() {
        let of = |hash| binary(&[("opt_stage.wasm".to_owned(), Hash128(hash))]);
        assert!(of(1).is_some());
        assert_eq!(of(1), of(1));
        assert_ne!(of(1), of(2));
    }
}
