//! Shared native std fixture loaded from the same manifest as the CLI, and a
//! small std of a test's own.
use hd_base::Hash128;
use hd_cache::{CacheStore, EntryKind, MemoryStore, OverlayStore};
use hd_project::{MemorySources, SourceSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

fn installation() -> (PathBuf, PathBuf) {
    std::env::var_os("HD_STD").map_or_else(
        || {
            (
                PathBuf::from(hd_driver::DEV_STD_ROOT),
                PathBuf::from(hd_driver::DEV_STD_MANIFEST),
            )
        },
        |path| {
            let root = PathBuf::from(path);
            let manifest = root.join(hd_project::deps::stdlib::MANIFEST);
            (root, manifest)
        },
    )
}

/// Copies exactly the matching native manifest's files for isolated SDK tests.
/// Cost: one manifest decode and one copy per listed file, no tree traversal.
pub fn copy_std_fixture(destination: &std::path::Path) -> std::io::Result<()> {
    let (root, manifest) = installation();
    let bytes = std::fs::read(manifest)?;
    let decoded = hd_project::std_bundle::decode_manifest(&bytes).map_err(std::io::Error::other)?;
    if decoded.hash != hd_driver::NATIVE_STD_HASH {
        return Err(std::io::Error::other(
            "std fixture does not match this compiler",
        ));
    }
    std::fs::create_dir_all(destination)?;
    for file in decoded.files {
        let target = destination.join(file.path);
        std::fs::create_dir_all(
            target
                .parent()
                .ok_or_else(|| std::io::Error::other("std fixture path has no parent"))?,
        )?;
        std::fs::copy(root.join(file.path), target)?;
    }
    std::fs::write(destination.join(hd_project::deps::stdlib::MANIFEST), bytes)
}

pub fn std_library() -> &'static hd_driver::StandardLibrary {
    static STD: OnceLock<hd_driver::StandardLibrary> = OnceLock::new();
    STD.get_or_init(fresh_std_library)
}

/// A std library of its own, which no run has built an import index of.
#[must_use]
pub fn fresh_std_library() -> hd_driver::StandardLibrary {
    let (root, manifest) = installation();
    let source = hd_project::deps::stdlib::StdSources::open(
        &root,
        &manifest,
        hd_driver::NATIVE_STD_HASH,
        env!("CARGO_PKG_VERSION"),
        "set HD_STD",
    )
    .expect("matching native std source fixture");
    hd_driver::StandardLibrary::new(Arc::new(source), hd_driver::NATIVE_STD_HASH)
}

/// [`hd_driver::Host::serial`] over [`std_library`]: the host most tests
/// build, varying a field with `Host { executor, ..serial_host(s, st) }`.
#[must_use]
pub fn serial_host<'a>(
    sources: &'a dyn hd_project::SourceSet,
    store: &'a dyn hd_cache::CacheStore,
) -> hd_driver::Host<'a> {
    hd_driver::Host::serial(std_library(), sources, store)
}

/// The kinds of entry that [`warm_std_store`] shares: std's interfaces, its
/// checked bodies and its clean parses. No key of theirs holds anything of
/// the program (`crates/hd_cache/DESIGN.md` §5.3), so they are what a build
/// from an empty store makes. An owned body, a unit, loan facts or a link
/// can depend on the program, so every test makes its own.
const STD_KINDS: [EntryKind; 3] = [EntryKind::Depfiles, EntryKind::Check, EntryKind::Parse];

/// Keeps what a build writes of [`STD_KINDS`].
struct StdEntries<'a>(&'a MemoryStore);

impl CacheStore for StdEntries<'_> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.0.get(kind, key)
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        if STD_KINDS.contains(&kind) {
            self.0.put(kind, key, bytes);
        }
    }
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        self.0.touch(kind, key);
    }
}

/// A test's store: empty, over the checked std that every test of the
/// process reads and none changes. A build in it does all the work of the
/// program's own modules and none of std's front half, most of a small
/// program's cold build.
///
/// A test takes a `MemoryStore` of its own when it counts or compares std's
/// own checks, or the order std is built in.
///
/// Cost: two builds of `warm_std.hd`, about 3 s of one core, once a test
/// binary, and one read of what they wrote in each of its processes
/// ([`kept`](crate::kept::kept)).
/// What is shared does not depend on which test asks first: every later build
/// writes to its own memory.
#[must_use]
pub fn warm_std_store() -> OverlayStore<'static> {
    static STD: OnceLock<MemoryStore> = OnceLock::new();
    // On a thread of its own, so the build adds nothing to what the asking
    // test counts and is not keyed as the compiler that test plays.
    OverlayStore::new(STD.get_or_init(|| {
        // cost: one thread and two builds of a small program, once a binary.
        let make = || {
            let built = std::thread::spawn(build_std).join();
            written(&built.expect("std builds for the shared store"))
        };
        stored(&crate::kept::kept("std", make))
    }))
}

/// The entries of `store`, which only [`StdEntries`] wrote to, in one run of
/// bytes. cost: one copy of each.
fn written(store: &MemoryStore) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    let entries = store.drain_new();
    w.len_of(&entries);
    for (kind, key) in entries {
        let of_std = STD_KINDS.iter().position(|k| *k == kind).expect("std's");
        w.u8(u8::try_from(of_std).expect("a few kinds"));
        w.hash(key);
        w.blob(&store.get(kind, &key).expect("a written entry"));
    }
    w.bytes
}

/// A store of what [`written`] gave.
fn stored(bytes: &[u8]) -> MemoryStore {
    let store = MemoryStore::default();
    let mut r = hd_base::wire::Reader::new(bytes);
    for _ in 0..r.count() {
        let kind = STD_KINDS[usize::from(r.u8())];
        let key = r.hash();
        store.put(kind, &key, r.blob());
    }
    assert!(r.at_end(), "the shared std reads as it was written");
    store
}

fn build_std() -> MemoryStore {
    let store = MemoryStore::default();
    let mut sources = MemorySources::default();
    sources.insert("main.hd", include_str!("warm_std.hd"));
    let entries = StdEntries(&store);
    // A test build has interface records of its own.
    for goal in [
        hd_driver::Goal::Program {
            entry: "main".into(),
        },
        hd_driver::Goal::CheckTests,
    ] {
        // No test's package, so no test finds this program's own entries.
        let out = hd_driver::build(&serial_host(&sources, &entries), "warm_std", &goal);
        assert!(out.diags.is_empty(), "{}", out.render());
    }
    store
}

#[must_use]
pub fn std_sources() -> MemorySources {
    let std = std_library();
    let mut sources = MemorySources::default();
    for file in std.list() {
        let Some(text) = std.text(&file.path) else {
            // The shared provider retains the validation failure. Every
            // harness Host uses it too, so the driver reports that failure
            // before using this snapshot. Never return partial std metadata.
            return MemorySources::default();
        };
        sources.insert(&file.path, &text);
    }
    sources
}

/// The property engine's module (`std.testing.engine`), which a test
/// harness runs property cases with: built once per test binary, and read by
/// each of its processes ([`kept`](crate::kept::kept)).
#[must_use]
pub fn engine_wasm() -> &'static [u8] {
    static ENGINE: OnceLock<Vec<u8>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        crate::kept::kept("engine", || {
            let store = hd_cache::MemoryStore::default();
            let none = MemorySources::default();
            let host = crate::serial_host(&none, &store);
            hd_driver::engine_wasm(&host, hd_driver::OptLevel::Optimized)
                .expect("the property engine builds")
                .to_vec()
        })
    })
}

/// [`engine_wasm`] in a file, for a Node host's `HD_TEST_ENGINE`: named by
/// its bytes' hash in the temporary directory, so every test process of
/// one build shares one file, written once through a rename.
#[must_use]
pub fn engine_file() -> &'static std::path::Path {
    static FILE: OnceLock<PathBuf> = OnceLock::new();
    FILE.get_or_init(|| {
        use std::hash::{Hash, Hasher};
        let bytes = engine_wasm();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        let dir = std::env::temp_dir();
        let path = dir.join(format!("hd-test-engine-{:016x}.wasm", hasher.finish()));
        if !path.exists() {
            let partial = dir.join(format!("hd-test-engine-{}.partial", std::process::id()));
            std::fs::write(&partial, bytes).expect("write the property engine");
            std::fs::rename(&partial, &path).expect("place the property engine");
        }
        path
    })
}

/// `text` with its module documentation (`lex.doc.module.v2`: the leading
/// `##` lines and the blank line after them) made plain `#` comments of
/// the same length. The case goes before the module, where that block
/// would document nothing (`doc-comment-without-target`). Every harness or
/// test that puts code in front of a std module's text uses this.
#[must_use]
pub fn demote_module_doc(text: &str) -> String {
    let block = text
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("##"))
        .map(str::len)
        .sum::<usize>();
    let blank = text[block..]
        .split_inclusive('\n')
        .next()
        .is_some_and(|line| line.trim().is_empty());
    if block == 0 || !blank {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for line in text[..block].split_inclusive('\n') {
        out.push_str("# ");
        out.push_str(&line[2..]);
    }
    out.push_str(&text[block..]);
    out
}

/// The bytes of a small std for a test, in the form that
/// `selfhost/src/bin/std_files.hd` writes (`hd_project::std_bundle`): a
/// manifest that `hd` of `version` built, or with none a bundle. Its identity
/// is the hash of what follows it, which no reader compares with the files.
///
/// # Panics
/// A length is past 4 GB.
#[must_use]
pub fn std_archive(files: &[(&str, &str)], version: Option<&str>) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    if let Some(version) = version {
        w.str(version);
    }
    w.len_of(files);
    let mut offset = 0;
    for (path, text) in files {
        w.str(path);
        w.u64(offset);
        w.u64(text.len() as u64);
        w.hash(hd_project::content_stamp(text.as_bytes()));
        offset += text.len() as u64;
        if version.is_some() {
            let mut skim = hd_base::wire::Writer::default();
            if std::path::Path::new(path).extension() == Some("hd".as_ref()) {
                crate::file_skim(text).write(&mut skim);
            }
            w.blob(&skim.bytes);
        }
    }
    if version.is_none() {
        for (_, text) in files {
            w.bytes.extend_from_slice(text.as_bytes());
        }
    }
    let magic = if version.is_some() {
        *b"HDSTM\0\0\x02"
    } else {
        *b"HDSTD\0\0\x01"
    };
    let identity = hd_base::hash128(&w.bytes).0.to_le_bytes();
    [&magic[..], &identity, &w.bytes].concat()
}

#[cfg(test)]
mod tests {
    use super::{build_std, serial_host, warm_std_store};
    use hd_cache::{CacheStore, EntryKind, MemoryStore};
    use hd_driver::{Goal, OptLevel, Output, Packages, build_packages};

    fn hello(store: &dyn CacheStore, level: OptLevel) -> Output {
        let mut sources = hd_project::MemorySources::default();
        sources.insert(
            "main.hd",
            "pub fn main() -> void $ Console:\n    println(\"${[+1, +2].len()}\")\n",
        );
        let packages = Packages {
            level,
            ..Packages::default()
        };
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = build_packages(&serial_host(&sources, store), "app", &packages, &goal);
        assert!(out.diags.is_empty(), "{}", out.render());
        out
    }

    /// A build over the shared std checks the program's module alone, and
    /// gives the interfaces, the check keys and the module of a build from
    /// an empty store, whose own std entries are the shared ones, byte for
    /// byte. So a test loses nothing by reading std from there.
    #[test]
    fn the_shared_std_is_the_one_an_empty_store_makes() {
        let shared = build_std();
        for level in OptLevel::ALL {
            let empty = MemoryStore::default();
            let cold = hello(&empty, level);
            let warm = hello(&warm_std_store(), level);
            assert!(cold.counters.modules_checked.len() > 50);
            assert_eq!(warm.counters.modules_checked, ["app.main"]);
            assert_eq!(warm.counters.ifaces_built, ["app.main"]);
            assert_eq!(warm.counters.check_keys, cold.counters.check_keys);
            assert_eq!(warm.ifaces, cold.ifaces);
            assert!(warm.wasm.is_some() && warm.wasm == cold.wasm, "{level:?}");
            // What only the passes and the link make is no part of it.
            assert_eq!(warm.counters.bodies_owned, cold.counters.bodies_owned);
            assert_eq!(warm.counters.units_emitted, cold.counters.units_emitted);
            for (module, key) in &cold.counters.check_keys {
                if module.starts_with("std") {
                    let made = empty.get(EntryKind::Check, key);
                    assert!(made.is_some(), "{module}");
                    assert!(made == shared.get(EntryKind::Check, key), "{module}");
                }
            }
        }
    }
}
