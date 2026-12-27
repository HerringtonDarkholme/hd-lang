//! Anchors to source lines (`docs/compiler/back-half.md` §13.8 "Positions", `crates/hd_wasm/DESIGN.md`
//! §15.9). A linked module's `hd.lines` names a call by its anchor: an
//! item's stable path and a TIR instruction index in that item's body. The
//! anchor is resolved against the current sources: the module's `check` entry
//! says where each instruction stands, as a code line and the newlines after
//! it (`selfhost/src/check/frames.hd`), and the file's skim which line that
//! code line is on. So a comment edit above a panic moves the line it reports,
//! and nothing compiled or cached; and no body is decoded and no file parsed
//! (#2423).
//!
//! A frame names its function as hd names it, not by its stable path: a
//! module's path as its declarations print (trait.typeid.name.*), then the
//! function, a method after its type's name with no generic arguments
//! (`std.collections.List.remove`), and a test case's body as
//! `test "NAME"`. The module carries its printed path, so the line table
//! keeps stable paths and a release build's `hd.names` names the same.

use std::sync::{Arc, OnceLock};

use hd_base::wire::Reader;
use hd_base::{BuildProfile, HashMap, leb};

/// What resolves anchors for one built program: each of its modules, by
/// module path, with the path its frames print; and its test cases'
/// registered names, by their bodies' stable paths.
pub struct Positions {
    modules: HashMap<String, (String, Arc<ModuleSource>)>,
    tests: HashMap<String, String>,
}

/// The modules of the programs one command builds, each kept once: the
/// unit-test program, every integration test and every doc test read the
/// same std modules, which are kept and decoded once for all of them.
#[derive(Default)]
pub struct PositionPool {
    by_path: HashMap<String, Vec<Arc<ModuleSource>>>,
}

/// One module as a run saw it, decoded when an anchor of it is first asked
/// for.
pub struct ModuleSource {
    pub file: String,
    /// The profile whose body of a configured pair the program has.
    pub profile: BuildProfile,
    pub check: Arc<[u8]>,
    /// The line of each of the file's code lines.
    pub code_lines: Arc<[u32]>,
    bodies: OnceLock<HashMap<String, Body>>,
}

/// How the frames of one body are named and where they stand.
#[derive(Default)]
pub struct Body {
    name: String,
    hidden: bool,
    /// Its operations whose `usize` type is a literal's default, by
    /// instruction, each with the name of the local it reads.
    fallback: Vec<(u32, Option<String>)>,
    /// The first instruction of each run on one line, and that line; 0 for
    /// instructions that no source writes.
    runs: Vec<(u32, u32)>,
}

impl PositionPool {
    fn module(&mut self, path: &str, new: ModuleSource) -> Arc<ModuleSource> {
        let same = self.by_path.entry(path.to_owned()).or_default();
        if let Some(m) = same.iter().find(|m| {
            m.file == new.file
                && m.profile == new.profile
                && m.code_lines == new.code_lines
                && m.check == new.check
        }) {
            return Arc::clone(m);
        }
        let m = Arc::new(new);
        same.push(Arc::clone(&m));
        m
    }
}

impl Positions {
    pub(crate) fn new(pool: &mut PositionPool, output: &crate::Output) -> Self {
        let mut modules = Vec::new();
        for (m, path) in output.modules.iter().enumerate() {
            if let Some(check) = &output.checks[m]
                && let Some(code_lines) = output.code_lines.get(m)
            {
                let source = ModuleSource::new(
                    output.files[m].clone(),
                    output.profile,
                    Arc::clone(check),
                    Arc::clone(code_lines),
                );
                let source = pool.module(path, source);
                modules.push((path.clone(), output.printed[m].clone(), source));
            }
        }
        Self::of(modules, output.test_bodies.iter().cloned().collect())
    }

    /// Positions over `modules` (module path, printed path, source) and
    /// the test cases' names `tests`.
    #[must_use]
    pub fn of(
        modules: Vec<(String, String, Arc<ModuleSource>)>,
        tests: HashMap<String, String>,
    ) -> Self {
        let mut found = Self {
            modules: HashMap::default(),
            tests,
        };
        for (path, printed, source) in modules {
            found.modules.entry(path).or_insert((printed, source));
        }
        found
    }

    /// The body of the item with stable path `item` (`pkg/mod/f`, the path a
    /// function's name holds) with its module's file, or `None` when the run
    /// checked no such body.
    #[must_use]
    pub fn body(&self, item: &str) -> Option<(&str, &Body)> {
        let (_, source) = self.module_of(item)?;
        Some((source.file.as_str(), source.bodies().get(item)?))
    }

    /// The package-relative file and 1-based line of instruction `inst` in
    /// the body of `item`. A call stands at the end of its argument list, any
    /// other instruction at the start of its source expression.
    #[must_use]
    pub fn line(&self, item: &str, inst: u32) -> Option<(&str, u32)> {
        let (file, body) = self.body(item)?;
        Some((file, body.line(inst)?))
    }

    /// [`Body::hidden`] of the body of `item`.
    #[must_use]
    pub fn hidden(&self, item: &str) -> bool {
        self.body(item).is_some_and(|(_, body)| body.hidden)
    }

    /// [`Body::fallback`] in the body of `item`.
    #[must_use]
    pub fn fallback(&self, item: &str, inst: u32) -> Option<Option<&str>> {
        self.body(item)?.1.fallback(inst)
    }

    /// Entry-generated count code has no source expression. Locate it at
    /// the first source instruction of its body, like a function prologue.
    #[cfg(feature = "checked-report")]
    pub(crate) fn entry_line(&self, item: &str) -> Option<(&str, u32)> {
        let (file, body) = self.body(item)?;
        let lines = body.runs.iter().map(|run| run.1);
        Some((file, lines.filter(|line| *line != 0).min()?))
    }

    /// The function a frame in the body of the item with stable path
    /// `item` names (`cli.test.report.frame`): a test case's body by its
    /// registered name, as `test "sums prices"`, any other body by its
    /// module's printed path and its name in the module, as
    /// `shop.cart.total` or `std.collections.List.remove`. A body the
    /// run did not check keeps its stable path.
    #[must_use]
    pub fn name(&self, item: &str) -> String {
        if let Some(case) = self.tests.get(item) {
            return format!("test {}", quoted(case));
        }
        let Some((printed, source)) = self.module_of(item) else {
            return item.to_owned();
        };
        match source.bodies().get(item) {
            None => item.to_owned(),
            Some(b) if printed.is_empty() => b.name.clone(),
            Some(b) => format!("{printed}.{}", b.name),
        }
    }

    /// The module that declares an item, from its stable path: the package,
    /// then the module's segments, then the item (`PathTable::print`). A
    /// package's root module has no segment of its own. The module comes
    /// with the path its frames print.
    fn module_of(&self, item: &str) -> Option<(&str, &ModuleSource)> {
        let (package, rest) = item.split_once('/')?;
        let find = |path: &str| {
            crate::work::position_module_probe();
            let (printed, m) = self.modules.get(path)?;
            Some((printed.as_str(), &**m))
        };
        rest.split_once('/')
            .and_then(|(module, _)| find(&[package, module].join(".")))
            .or_else(|| find(package))
    }
}

impl Body {
    /// The 1-based line of the instruction `inst`.
    #[must_use]
    pub fn line(&self, inst: u32) -> Option<u32> {
        let k = self.runs.partition_point(|run| run.0 <= inst);
        let line = self.runs.get(k.checked_sub(1)?)?.1;
        (line != 0).then_some(line)
    }

    /// Whether a panic's frame list leaves its frames out: a `@track_caller`
    /// function's body, so the list names its caller (`fn.caller.frames`).
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Whether the instruction `inst` is an operation whose `usize` type is a
    /// literal's default (`flow.panic.report.fallback`): `Some` with the name
    /// of the local it reads, when it reads one.
    #[must_use]
    #[expect(
        clippy::option_option,
        reason = "an operation without a local is not one without the note"
    )]
    pub fn fallback(&self, inst: u32) -> Option<Option<&str>> {
        let at = self.fallback.binary_search_by_key(&inst, |r| r.0).ok()?;
        Some(self.fallback[at].1.as_deref())
    }
}

impl ModuleSource {
    #[must_use]
    pub fn new(
        file: String,
        profile: BuildProfile,
        check: Arc<[u8]>,
        code_lines: Arc<[u32]>,
    ) -> Self {
        Self {
            file,
            profile,
            check,
            code_lines,
            bodies: OnceLock::new(),
        }
    }

    /// The module's bodies by item path, the first of equal ones.
    fn bodies(&self) -> &HashMap<String, Body> {
        self.bodies.get_or_init(|| {
            let mut out = HashMap::default();
            let sections = crate::split_sections(&self.check).unwrap_or_default();
            let frames = sections.get(7).copied().unwrap_or_default();
            for (path, profile, body) in rows(frames, &self.code_lines) {
                if used(profile, self.profile) {
                    out.entry(path).or_insert(body);
                }
            }
            out
        })
    }
}

/// The bodies of a `check` entry that a program of the build profile `profile`
/// may have, each with its path and its stored form.
pub(crate) fn bodies<'b>(
    (bodies, frames): (&'b [u8], &[u8]),
    profile: BuildProfile,
) -> Vec<(String, &'b [u8])> {
    let mut r = Reader::new(bodies);
    let n = r.count();
    let rows = rows(frames, &[]).into_iter().take(n);
    let bodies = rows.filter_map(|(path, of, _)| {
        r.hash();
        let bytes = r.blob();
        used(of, profile).then_some((path, bytes))
    });
    bodies.collect()
}

/// Whether a body of the profile `of` ([`rows`]) is one of a `profile` build.
fn used(of: u8, profile: BuildProfile) -> bool {
    of == 0
        || of
            == match profile {
                BuildProfile::Checked => 2,
                BuildProfile::Release => 4,
            }
}

/// The flag of a body whose frames are left out; the others are its profile's.
const HIDDEN: u8 = 1;

/// The section of a `check` entry that `write_frames` of
/// `selfhost/src/check/frames.hd` makes, in the order of the entry's bodies:
/// each body's path, and its profile's flag where it is one of a configured
/// pair.
fn rows(frames: &[u8], code_lines: &[u32]) -> Vec<(String, u8, Body)> {
    let mut r = Reader::new(frames);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let (path, name, flags) = (r.str().to_owned(), r.str().to_owned(), r.u8());
        let fallback = (0..r.count()).map(|_| (r.u32(), Some(r.str().to_owned())));
        let fallback = fallback.map(|(i, local)| (i, local.filter(|name| !name.is_empty())));
        let mut body = Body {
            name,
            hidden: flags & HIDDEN != 0,
            fallback: fallback.collect(),
            runs: Vec::new(),
        };
        let mut bytes = r.blob();
        if !r.ok() {
            break;
        }
        let mut number = || u32::try_from(leb::take(&mut bytes, 32)?).ok();
        let mut from = 0;
        while let (Some(n), Some(line), Some(newlines)) = (number(), number(), number()) {
            let start = match line {
                0 => None,
                1 => Some(0),
                k => code_lines.get(k as usize - 2).copied(),
            };
            let line = start.map_or(0, |start| start + newlines + 1);
            body.runs.push((from, line));
            from += n;
        }
        body.runs.push((from, 0));
        out.push((path, flags & !HIDDEN, body));
    }
    out
}

/// A test case's name as an hd string literal writes it.
#[must_use]
pub fn quoted(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    out.push('"');
    for c in name.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}
