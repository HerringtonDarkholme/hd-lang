//! Durable file writes: under a durable run, an `FsWrite` call syncs what
//! it changed before its result reaches the engine, which records the
//! result only then. A file whose bytes it wrote is synced; the directory
//! that holds an entry it added, removed or renamed is synced too. So a
//! recorded result's effect survives power loss, not only `kill -9`. An
//! ordinary run syncs nothing, as `std.fs` promises no more.
//!
//! What is synced, per call:
//! - a write or an append: the file, and its directory when the call
//!   created it;
//! - `create_dir`, a `remove`, `symlink`, `hard_link`: the directory that
//!   holds the entry; `create_dir_all`: the directory that holds each
//!   directory it made; `rename`: both directories, once when they are
//!   one; `copy`: the target, and its directory when it was absent;
//!   `create_temp_dir`: the temporary root;
//! - a write, `set_len` or a flush through an open file: the file; an
//!   `open` or `create` that made the file: its directory.
//!
//! Metadata alone (`set_readonly`, `set_permissions`, `set_times`) is not
//! synced: the durable guarantee (`docs/compiler/durable-runs.md`) covers a file's bytes and its
//! name.
//!
//! Reference: the rule that a new or renamed entry is durable only once
//! its directory is synced is ALICE's (Pillai et al., OSDI 2014, "All
//! File Systems Are Not Created Equal"); SQLite and `LevelDB` sync the
//! directory after creating a journal or renaming a manifest. On macOS
//! `File::sync_all` is `F_FULLFSYNC`, which flushes the disk's cache.
//!
//! Cost: per durable write, one `fsync` of the file, one `lstat` to learn
//! whether it is new, and one `fsync` of its directory when it is; per
//! namespace change, one or two directory `fsync`s; per created level of
//! a `create_dir_all`, one. An ordinary run pays one branch per call.

use std::io;
use std::path::{Path, PathBuf};

use super::api::Failure;
use super::sandbox::Place;

/// Syncs `file`, which a call wrote at `path`.
pub(crate) fn file(file: &std::fs::File, path: Option<&Path>) -> Result<(), Failure> {
    file.sync_all().map_err(|e| Failure::new("fsync", e))?;
    note(|| Synced::File(path.map_or_default(Path::to_owned)));
    Ok(())
}

/// Syncs an open file at `path` that a write through its handle changed.
pub(crate) fn handle(file: &std::fs::File, path: &str) -> io::Result<()> {
    file.sync_all()?;
    note(|| Synced::File(PathBuf::from(path)));
    Ok(())
}

/// Syncs the directory that holds `place`'s entry, where the platform
/// syncs directories (not on Windows: `Place::sync_holder`).
pub(crate) fn holder(place: &Place) -> Result<(), Failure> {
    if let Some(dir) = place.sync_holder().map_err(|e| Failure::new("fsync", e))? {
        note(|| Synced::Dir(dir));
    }
    Ok(())
}

/// Syncs the directory that holds each of `places`, once per directory,
/// in order.
pub(crate) fn holders(places: &[&Place]) -> Result<(), Failure> {
    let mut done: Vec<PathBuf> = Vec::new();
    for place in places {
        let dir = place.resolved().and_then(Path::parent).map(Path::to_owned);
        if dir.as_ref().is_some_and(|d| done.contains(d)) {
            continue;
        }
        holder(place)?;
        done.extend(dir);
    }
    Ok(())
}

/// Whether nothing is at `place` yet: an entry a write then creates.
pub(crate) fn absent(place: &Place) -> bool {
    place
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// One sync a durable call made, as a test of the storage order sees it
/// ([`trace`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Synced {
    /// A file's bytes, at its path.
    File(PathBuf),
    /// A directory's entries.
    Dir(PathBuf),
    /// A durable journal, synced at this length in bytes: the test's own
    /// sink notes it (`mark`).
    #[cfg(feature = "testing")]
    Journal(usize),
}

#[cfg(feature = "testing")]
type Trace = std::sync::Arc<std::sync::Mutex<Vec<Synced>>>;

#[cfg(feature = "testing")]
thread_local! {
    static TRACE: std::cell::RefCell<Option<Trace>> = const { std::cell::RefCell::new(None) };
}

/// Notes the sync `synced` gives in this thread's trace; it is not built
/// outside tests.
fn note(synced: impl FnOnce() -> Synced) {
    #[cfg(feature = "testing")]
    TRACE.with(|t| {
        if let Some(trace) = t.borrow().as_ref() {
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(synced());
        }
    });
    #[cfg(not(feature = "testing"))]
    let _ = synced;
}

/// What a new thread runs first to note its syncs in this thread's
/// trace, if it has one: a run's own thread does.
pub(crate) fn inherit() -> impl FnOnce() + Send {
    #[cfg(feature = "testing")]
    {
        let trace = TRACE.with(|t| t.borrow().clone());
        move || TRACE.with(|t| *t.borrow_mut() = trace)
    }
    #[cfg(not(feature = "testing"))]
    || {}
}

/// Runs `f`, and gives what it did with every sync this thread, and each
/// run it started, made meanwhile, in order: what power loss after each
/// point keeps.
#[cfg(feature = "testing")]
pub fn trace<T>(f: impl FnOnce() -> T) -> (T, Vec<Synced>) {
    let trace = Trace::default();
    TRACE.with(|t| *t.borrow_mut() = Some(trace.clone()));
    let value = f();
    TRACE.with(|t| *t.borrow_mut() = None);
    let synced = std::mem::take(
        &mut *trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    (value, synced)
}

/// Notes that a test's journal synced its first `len` bytes.
#[cfg(feature = "testing")]
pub fn mark(len: usize) {
    note(|| Synced::Journal(len));
}
