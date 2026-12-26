//! What the compiler tells `hd test --affected` (spec/cli/command-line.md,
//! "Affected Tests") of the test programs it builds: the hashes of the
//! sources and cases of each, and of what builds and runs them. The records
//! and the rest of a fingerprint are
//! `selfhost/src/command/test_records.hd`'s.

use std::path::{Path, PathBuf};

use hd_base::{Hash128, StableHasher};
use hd_driver::Output;
use hd_project::SourceSet as _;

use crate::disk;
use crate::engine::EngineKind;

/// A settled metadata match reuses its recorded content hash. Racy files
/// have no stamp and must be read, for data files and documentation alike.
pub(crate) fn held_hash(
    old: Option<(Hash128, Hash128)>,
    stamp: Option<Hash128>,
) -> Option<Hash128> {
    let stamp = stamp?;
    let (was, hash) = old?;
    (was == stamp).then_some(hash)
}

/// What builds and runs the tests of `program` on `engine`, besides its own
/// files: the `hd` binary, the engine, and the dependency set.
pub(crate) fn toolchain(program: &disk::Program, engine: EngineKind) -> Hash128 {
    let mut h = StableHasher::new("hd-test-toolchain");
    // The `hd` version: the compiler's build id is in each output's
    // toolchain key; the binary also holds the runner and the JS host.
    h.str(env!("CARGO_PKG_VERSION"));
    executable(&mut h, std::env::current_exe().ok().as_deref());
    h.str(std::env::consts::OS);
    h.str(std::env::consts::ARCH);
    h.str(&format!("{engine:?}"));
    if engine == EngineKind::Node {
        executable(&mut h, on_path("node").as_deref());
    }
    h.str(&program.package);
    h.u8(u8::from(program.single_file));
    for d in &program.deps {
        h.str(&d.name);
        h.str(&d.identity);
    }
    h.finish()
}

/// Hashes an executable by its path, size and modification time: a new
/// build of it changes them.
fn executable(h: &mut StableHasher, path: Option<&Path>) {
    let Some(path) = path else {
        h.str("<none>");
        return;
    };
    h.str(&path.to_string_lossy());
    match std::fs::metadata(path) {
        Ok(m) => {
            h.u64(m.len());
            let since = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            h.str(&format!("{since:?}"));
        }
        Err(_) => h.str("<unreadable>"),
    }
}

/// The first `name` on `PATH`, as the engine would start it.
fn on_path(name: &str) -> Option<PathBuf> {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(&exe))
        .find(|p| p.is_file())
}

/// The source part of the fingerprints of one build: its toolchain and
/// pipeline keys (the `hd` version, std, the engine target and the
/// pipeline), and the text hash of every file it read outside the root
/// package, a dependency's or std's. Texts enter by the hashes the build's
/// skims hold, so no file is read again here.
pub(crate) struct Build<'a> {
    out: &'a Output,
    /// Whether each of the output's files is one of the root package's.
    own: Vec<bool>,
    outside: Hash128,
}

/// The hash of output file `i`'s text: its skim's, else its text's.
fn text_hash(out: &Output, i: usize) -> Hash128 {
    out.source_hashes
        .get(i)
        .copied()
        .flatten()
        .unwrap_or_else(|| hd_base::hash128(out.texts.get(i).map_or("", |t| t).as_bytes()))
}

impl<'a> Build<'a> {
    pub(crate) fn new(out: &'a Output, sources: &disk::DiskSources) -> Build<'a> {
        let listed: hd_base::HashSet<String> = sources.list().into_iter().map(|e| e.path).collect();
        let own: Vec<bool> = out.files.iter().map(|f| listed.contains(f)).collect();
        let mut h = StableHasher::new("hd-test-outside");
        h.hash(out.toolchain);
        h.hash(out.pipeline);
        for (i, f) in out.files.iter().enumerate() {
            if !own[i] {
                h.str(f);
                h.hash(text_hash(out, i));
            }
        }
        Build {
            out,
            own,
            outside: h.finish(),
        }
    }

    /// The source hash of a program that reads the root package's files
    /// `keep` accepts.
    fn hash(&self, keep: &dyn Fn(usize) -> bool) -> Hash128 {
        let mut h = StableHasher::new("hd-test-sources");
        h.hash(self.outside);
        for (i, f) in self.out.files.iter().enumerate() {
            if self.own[i] && keep(i) {
                h.str(f);
                h.hash(text_hash(self.out, i));
            }
        }
        h.finish()
    }

    /// The source hash of the whole build: an integration test file's or a
    /// doc test's program, which reads only its own module and what it
    /// uses (`cli.package.file`).
    pub(crate) fn all(&self) -> Hash128 {
        self.hash(&|_| true)
    }

    /// The source hash of the unit tests of `file`, one module of the
    /// unit-test program: that module and the modules its uses reach, its
    /// `tests:` block's included, as `hd test FILE` builds it
    /// (`cli.package.file`), from the uses the build's skims found.
    /// Implementations live in the module of their trait or their target,
    /// so nothing outside that closure changes what its test cases do.
    pub(crate) fn module(&self, file: &str) -> Hash128 {
        let mut seen = vec![false; self.out.files.len()];
        let mut stack: Vec<usize> = self
            .out
            .files
            .iter()
            .position(|f| f == file)
            .into_iter()
            .collect();
        while let Some(i) = stack.pop() {
            if !std::mem::replace(&mut seen[i], true) {
                stack.extend(self.out.uses.get(i).into_iter().flatten().copied());
            }
        }
        self.hash(&|i| seen[i])
    }
}

/// What a fingerprint holds of a program's test cases,
/// which `hd test` stores with the program's build.
pub(crate) fn cases(cases: &[&hd_driver::TestCase]) -> Hash128 {
    let mut h = StableHasher::new("hd-test-cases");
    // What the source says of each case; never its export numbers, which
    // the other modules of the unit-test program shift.
    for c in cases {
        h.str(&c.file);
        h.u32(c.line);
        h.str(&c.name);
        h.str(&c.kind);
        h.str(&format!(
            "{:?}",
            (&c.ignore, &c.expect_panic, &c.unsupported)
        ));
    }
    h.finish()
}
