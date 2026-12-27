//! The modules of a build and their graph, which hd finds
//! (`selfhost/src/modules/job.hd`): this gives it the packages' files and
//! what each file's skim says of its uses, and reads its answers.
//!
//! An answer is kept under its job, with the answer to each request that
//! the job made. A warm run asks those again and starts no stage, and
//! neither does an edit that changes no use.

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{FileId, Hash128, ModuleId, Span, UnitId, hash128};
use hd_cache::CacheStore;
use hd_diag::Code;
use hd_project::{
    Module, ModuleTable, PackageIn, Role, Scope, ShownRoot, SourceEntry, Unit, role_of,
};

use crate::skims::FileSkim;
use crate::{HostPackage, ResultKey, Session, TestProgram, WasmTarget, toolchain};

/// The answers' client hash under their job's key ([`ResultKey`]).
const ANSWER: Hash128 = Hash128(0x4d4f_4455_4c45_5353);

/// The answer to `job`, kept in `store`, whose requests `ask` answers.
fn answered(
    store: &dyn CacheStore,
    job: &[u8],
    ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<Vec<u8>, String> {
    let at = ResultKey {
        toolchain: toolchain(WasmTarget::Wasm32, "modules"),
        key: hash128(job),
    };
    if let Some(kept) = at.read(store, ANSWER) {
        let mut r = Reader::new(&kept);
        let same = (0..r.count()).all(|_| hash128(&ask(r.blob())) == r.hash());
        let answer = r.blob();
        if same && r.ok() && r.at_end() {
            return Ok(answer.to_vec());
        }
    }
    let mut asked = 0;
    let mut requests = Writer::default();
    let answer = hd_syntax::modules(job, &mut |request| {
        let given = ask(request);
        asked += 1;
        requests.blob(request);
        requests.hash(hash128(&given));
        given
    })?;
    let mut kept = Writer::default();
    kept.u32(asked);
    kept.bytes.extend(requests.bytes);
    kept.blob(&answer);
    at.write(store, ANSWER, &kept.bytes);
    Ok(answer)
}

/// Rust std's case conversion of each text that `request` holds
/// (`module.path.unicode-version`).
fn cased(request: &mut Reader<'_>) -> Vec<u8> {
    let mut w = Writer::default();
    let n = request.count();
    w.u32(crate::u32_of(n));
    for _ in 0..n {
        let part = request.str();
        w.str(&part.to_lowercase().to_uppercase().to_lowercase());
    }
    w.bytes
}

/// The answer to a job about modules, as `read` takes it and as it came. The
/// job's own requests `serve` answers by what each asks and the modules or
/// the REPL inputs it names.
fn answer<T>(
    store: &dyn CacheStore,
    job: &[u8],
    serve: &mut dyn FnMut(&str, &[usize]) -> Vec<u8>,
    read: impl FnOnce(&mut Reader<'_>) -> Option<T>,
) -> Result<(T, Vec<u8>), String> {
    let bytes = answered(store, job, &mut |request| {
        if let Some(parts) = request.strip_prefix(b"cased") {
            cased(&mut Reader::new(parts))
        } else if let Some(modules) = request.strip_prefix(b"facts") {
            serve("facts", &ids(&mut Reader::new(modules)))
        } else if let Some(numbers) = request.strip_prefix(b"held") {
            serve("held", &ids(&mut Reader::new(numbers)))
        } else {
            let one = ["text", "source", "before"].iter().find_map(|&what| {
                let number = request.strip_prefix(what.as_bytes())?;
                Some((what, Reader::new(number).u32() as usize))
            });
            one.map_or_else(Vec::new, |(what, number)| serve(what, &[number]))
        }
    })?;
    let mut r = Reader::new(&bytes);
    let found = read(&mut r)
        .filter(|_| r.ok() && r.at_end())
        .ok_or_else(|| "the `lex` stage's answer about modules does not read".to_owned())?;
    Ok((found, bytes))
}

fn ids(r: &mut Reader<'_>) -> Vec<usize> {
    (0..r.count()).map(|_| r.u32() as usize).collect()
}

fn module_ids(r: &mut Reader<'_>) -> Vec<ModuleId> {
    (0..r.count())
        .map(|_| ModuleId::from_raw(r.u32()))
        .collect()
}

/// The files of a run's packages, by package and then in the order their
/// sets list them.
#[derive(Default)]
pub struct Listing {
    /// Each file's package and its path there.
    pub files: Vec<(u16, String)>,
    /// Per file, its stamp ([`SourceEntry::stamp`]).
    pub stamps: Vec<Hash128>,
    /// Per package, where its files end.
    ends: Vec<usize>,
}

/// The files of `packages`. A dependency is its library alone, whose test
/// code, executables and tasks are never built (`module.test.code`), so an
/// edit of those changes no key.
#[must_use]
pub fn listing(packages: &[PackageIn<'_>]) -> Listing {
    let mut out = Listing::default();
    for (p, package) in (0u16..).zip(packages) {
        for SourceEntry { path, stamp } in package.sources.list() {
            if package.scope == Scope::All || role_of(&path) == Role::Lib {
                out.files.push((p, path));
                out.stamps.push(stamp);
            }
        }
        out.ends.push(out.files.len());
    }
    out
}

/// The modules of `packages`, whose files are `listing`: the root package
/// first, and std last in a build.
///
/// # Errors
/// The stage failed.
pub fn discover(
    packages: &[PackageIn<'_>],
    listing: &Listing,
    store: &dyn CacheStore,
) -> Result<ModuleTable, String> {
    let starts = std::iter::once(&0).chain(&listing.ends);
    let ranges: Vec<_> = starts.zip(&listing.ends).map(|(a, b)| *a..*b).collect();
    let mut w = Writer::default();
    w.len_of(packages);
    for (p, files) in packages.iter().zip(&ranges) {
        w.str(p.name);
        w.str(p.identity);
        w.u8(u8::from(p.scope == Scope::Library));
        requires(&mut w, &p.requires);
        w.len_of(&p.entries);
        for entry in &p.entries {
            w.str(entry);
        }
        requires(&mut w, &p.dev_requires);
        let files = &listing.files[files.clone()];
        w.len_of(files);
        for (_, path) in files {
            w.str(path);
        }
    }
    let mut table = ModuleTable {
        packages: packages.iter().map(|p| p.name.to_owned()).collect(),
        identities: packages.iter().map(|p| p.identity.to_owned()).collect(),
        ..ModuleTable::default()
    };
    let place = |package: u16, at: u32| {
        let files = ranges.get(usize::from(package))?.clone();
        Some(files.start + at as usize).filter(|k| files.contains(k))
    };
    let ((), bytes) = answer(
        store,
        &[b"t", &w.bytes[..]].concat(),
        &mut |_, _| Vec::new(),
        |r| read_table(r, &mut table, listing, &place),
    )?;
    table.listing = w.bytes;
    table.answer = bytes;
    let found = u64::try_from(table.modules.len()).unwrap_or(u64::MAX);
    hd_base::work::add(hd_base::work::Counter::DiscoveredFiles, found);
    Ok(table)
}

fn requires(w: &mut Writer, list: &[(String, u16)]) {
    w.len_of(list);
    for (key, package) in list {
        w.str(key);
        w.u32(u32::from(*package));
    }
}

/// Fills `table` in. `place` is that of a package's file by its place in the package.
fn read_table(
    r: &mut Reader<'_>,
    table: &mut ModuleTable,
    listing: &Listing,
    place: &dyn Fn(u16, u32) -> Option<usize>,
) -> Option<()> {
    for _ in 0..r.count() {
        table.roots.push(r.str().to_owned());
        // What its use roots name of other packages.
        for _ in 0..r.count() {
            r.str();
            r.str();
        }
        for _ in 0..r.count() {
            r.str();
            r.str();
            r.u8();
        }
    }
    for m in 0..r.count() {
        let id = ModuleId::from_raw(crate::u32_of(m));
        let package = u16::try_from(r.u32()).ok()?;
        let at = place(package, r.u32())?;
        table.sources.push(listing.files[at].clone());
        table.stamps.push(listing.stamps[at]);
        table.files.push(r.str().to_owned());
        let path = r.str().to_owned();
        // What `self` names, and what `super` does not move above.
        r.str();
        r.str();
        let module = Module {
            id,
            file: FileId::from_raw(id.raw()),
            package,
            path,
            role: match r.u8() {
                0 => Role::Lib,
                1 => Role::Exe,
                2 => Role::Test,
                _ => Role::Task,
            },
            unit: UnitId::NONE,
        };
        // Whether it is a program of its own, and what its uses may name of
        // the dev dependencies.
        r.u8();
        r.u8();
        table.by_path.entry(module.path.clone()).or_insert(id);
        table.modules.push(module);
    }
    for _ in 0..r.count() {
        let file = FileId::from_raw(r.u32());
        let code = Code::from_name(r.str())?;
        table.problems.push((file, code, r.str().to_owned()));
    }
    for _ in 0..r.count() {
        let package = u16::try_from(r.u32()).ok()?;
        let at = place(package, r.u32())?;
        table.outside.push(listing.files[at].clone());
    }
    for _ in 0..r.count() {
        table.shown_roots.push(ShownRoot {
            root: r.str().to_owned(),
            ident: r.str().to_owned(),
            key: {
                let named = r.u8() != 0;
                let key = r.str();
                named.then(|| key.to_owned())
            },
        });
    }
    for _ in 0..r.count() {
        table.package_cycles.push(r.str().to_owned());
    }
    Some(())
}

/// What the graph says of a module.
#[derive(Clone, Debug, Default)]
pub(crate) struct Named {
    /// Whether the run reads the module: a REPL input's reads those that
    /// the input reaches.
    pub reached: bool,
    /// The modules its library code uses: its unit edges.
    pub library: Vec<ModuleId>,
    /// The modules only its `tests:` block uses, which make no unit edge
    /// (`module.cycle.test-code`) and widen only the test role's closure.
    pub tests: Vec<ModuleId>,
    /// Whether code outside its package may name it, so its documentation
    /// has a page.
    pub open: bool,
    /// The nearest module above it, whose `pub use` lines decide whether it
    /// is visible (`module.vis.parent`).
    pub above: Option<ModuleId>,
}

/// The span of a diagnostic about no file.
pub(crate) const NOWHERE: Span = Span {
    file: FileId::from_raw(u32::MAX),
    lo: 0,
    hi: 0,
};

/// What the graph gives a table: its units, and per module, its unit.
pub(crate) struct Units {
    pub units: Vec<Unit>,
    pub modules: Vec<UnitId>,
}

impl Units {
    pub fn apply(self, table: &mut ModuleTable) {
        table.units = self.units;
        for (module, unit) in table.modules.iter_mut().zip(self.modules) {
            module.unit = unit;
        }
    }
}

/// What the graph job gives.
pub(crate) struct Graphed {
    /// Per module: the modules it depends on, sorted, itself left out.
    pub deps: Vec<Vec<ModuleId>>,
    pub units: Units,
    pub named: Vec<Named>,
    /// Each forbidden loop's diagnostic (`module.cycle.siblings`).
    pub loops: Vec<(Span, String)>,
    pub decided: Decided,
}

/// What the run's settings and its packages decide before any file is checked
/// (`selfhost/src/modules/settings.hd`).
pub(crate) struct Decided {
    /// The hashes that keys hold: of the root package, of what it decides of
    /// its dependencies' checks, and of the host traits that its packages'
    /// tables list.
    pub package: Hash128,
    pub settings: Hash128,
    pub contract: Option<Hash128>,
    /// How a panic frame names each module (`cli.test.report.frame`).
    pub framed: Vec<String>,
    /// The REPL inputs among the modules, by number: the module of each, and
    /// whether its session holds `src/lib.hd`.
    pub inputs: Vec<(u32, usize, bool)>,
    /// The whole answer, for the front stage, which reads more of it.
    pub answer: Vec<u8>,
}

/// The REPL input that a build is about ([`crate::Goal::ReplInput`]).
pub(crate) struct ReplInput<'a> {
    pub number: u32,
    /// [`crate::Packages::inputs_from`], or `number`.
    pub from: u32,
    pub completing: bool,
    /// [`crate::Packages::failed_inputs`].
    pub failed: &'a [u32],
    pub session: Option<&'a Session>,
}

impl ReplInput<'_> {
    fn write(&self, w: &mut Writer) {
        w.u32(self.number);
        w.u32(self.from);
        w.u8(u8::from(self.completing));
        w.len_of(self.failed);
        for number in self.failed {
            w.u32(*number);
        }
    }

    /// What the session keeps of each of `numbers`: whether its session holds
    /// the library, and its providers.
    /// Cost: one lookup per number, one text per provider.
    fn held(&self, numbers: &[usize]) -> Vec<u8> {
        let mut w = Writer::default();
        for &number in numbers {
            let kept =
                |session: &Session| Some(session.inputs.get(&crate::u32_of(number))?.clone());
            let kept = self.session.and_then(kept);
            w.u8(u8::from(kept.is_some()));
            let Some(kept) = kept else { continue };
            w.u8(u8::from(kept.lib));
            w.len_of(&kept.providers);
            for provider in &kept.providers {
                w.str(provider);
            }
        }
        w.bytes
    }

    /// The last input below `number` that the session keeps, and whether its
    /// session holds the library.
    fn before(&self, number: usize) -> Vec<u8> {
        let mut w = Writer::default();
        let last = |s: &'_ Session| {
            let (number, entries) = s.inputs.range(..crate::u32_of(number)).next_back()?;
            Some((*number, entries.lib))
        };
        let last = self.session.and_then(last);
        w.u8(u8::from(last.is_some()));
        if let Some((number, library)) = last {
            w.u32(number);
            w.u8(u8::from(library));
        }
        w.bytes
    }
}

/// The settings that a run's keys hold.
pub(crate) struct Settings<'a> {
    pub single_file: bool,
    pub checked: bool,
    pub report: bool,
    pub profile: Option<&'a [String]>,
    pub hosts: &'a [HostPackage],
    pub repl: Option<ReplInput<'a>>,
}

impl Settings<'_> {
    fn write(&self, w: &mut Writer) {
        for on in [self.single_file, self.checked, self.report] {
            w.u8(u8::from(on));
        }
        texts(w, self.profile);
        // A package without a trait changes no key.
        let listing: Vec<_> = self.hosts.iter().filter(|host| host.lists()).collect();
        w.len_of(&listing);
        for host in listing {
            w.u32(host.package.into());
            w.str(&host.identity);
            optional(w, host.versioned_source.as_deref());
            w.len_of(host.listed());
            for entry in host.listed() {
                w.str(&entry.trait_path);
                optional(w, entry.c.as_deref());
            }
        }
    }
}

pub(crate) fn optional(w: &mut Writer, text: Option<&str>) {
    w.u8(u8::from(text.is_some()));
    if let Some(text) = text {
        w.str(text);
    }
}

pub(crate) fn texts(w: &mut Writer, of: Option<&[String]>) {
    w.u8(u8::from(of.is_some()));
    if let Some(of) = of {
        w.len_of(of);
        for text in of {
            w.str(text);
        }
    }
}

/// The module graph of `table`, whose units it groups: of what the REPL input
/// of `settings` reaches, or of every module. `skims` gives the skims of the
/// modules asked for, and `text` a module's text, asked only for a loop and
/// for what a REPL input's session holds.
pub(crate) fn graph(
    table: &ModuleTable,
    store: &dyn CacheStore,
    settings: &Settings<'_>,
    skims: &dyn Fn(&[usize]) -> Vec<Arc<FileSkim>>,
    text: &dyn Fn(usize) -> Arc<str>,
) -> Result<Graphed, String> {
    let mut job = Writer::default();
    job.u8(if settings.repl.is_some() { b'r' } else { b'g' });
    job.bytes.extend(&table.listing);
    settings.write(&mut job);
    let facts = |w: &mut Writer, modules: &[usize]| {
        for skim in skims(modules) {
            write_facts(w, &skim);
        }
    };
    match &settings.repl {
        None => facts(&mut job, &(0..table.modules.len()).collect::<Vec<_>>()),
        Some(repl) => repl.write(&mut job),
    }
    let mut serve = |what: &str, modules: &[usize]| {
        let mut w = Writer::default();
        if what == "facts" {
            facts(&mut w, modules);
        } else if what == "source" {
            w.str(&text(modules[0]));
        } else if let ("held" | "before", Some(repl)) = (what, &settings.repl) {
            return match what {
                "held" => repl.held(modules),
                _ => repl.before(modules[0]),
            };
        } else if what == "held" {
            // No session: nothing is kept of any input.
            w.bytes.resize(modules.len(), 0);
        } else {
            w.str(&text(modules[0]));
            let skim = &skims(modules)[0];
            w.len_of(&skim.use_lines);
            for (lo, hi) in &skim.use_lines {
                w.u32(*lo);
                w.u32(*hi);
            }
        }
        w.bytes
    };
    let (mut found, bytes) = answer(store, &job.bytes, &mut serve, |r| read_graph(r, table))?;
    found.decided.answer = bytes;
    Ok(found)
}

/// What the graph reads of a file: its uses as written, and what decides
/// which it makes without a line.
fn write_facts(w: &mut Writer, skim: &FileSkim) {
    for (paths, shapes) in [
        (&skim.use_paths, &skim.use_shapes),
        (&skim.test_uses, &skim.test_shapes),
    ] {
        w.len_of(paths);
        for (path, shape) in paths.iter().zip(shapes) {
            w.str(path);
            w.u8(u8::from(shape.public) | u8::from(shape.grouped) << 1);
            w.len_of(&shape.names);
            for (name, _) in &shape.names {
                w.str(name);
            }
        }
    }
    w.u8(u8::from(skim.has_tests_block));
    w.u8(u8::from(skim.only_uses));
}

fn read_graph(r: &mut Reader<'_>, table: &ModuleTable) -> Option<Graphed> {
    let mut deps = Vec::with_capacity(table.modules.len());
    let mut named = Vec::with_capacity(table.modules.len());
    let mut units = Units {
        units: Vec::new(),
        modules: Vec::with_capacity(table.modules.len()),
    };
    for _ in &table.modules {
        let reached = r.u8() != 0;
        // Whether its parent re-exports it.
        r.u8();
        let open = r.u8() != 0;
        // Whether a use line names no module.
        r.u8();
        units.modules.push(UnitId::from_raw(r.u32()));
        let above = Some(r.u32()).filter(|&m| m != u32::MAX);
        let library = module_ids(r);
        let tests = module_ids(r);
        deps.push(module_ids(r));
        named.push(Named {
            reached,
            library,
            tests,
            open,
            above: above.map(ModuleId::from_raw),
        });
        // The hash of the publication facts its uses read, and the names that
        // they spell.
        r.hash();
        r.blob();
    }
    for u in 0..r.count() {
        units.units.push(Unit {
            id: UnitId::from_raw(crate::u32_of(u)),
            path: r.str().to_owned(),
            package: u16::try_from(r.u32()).ok()?,
            modules: Vec::new(),
        });
        // The units that it uses, its height, and whether a package root in it
        // is named as a namespace.
        module_ids(r);
        r.u32();
        r.u8();
    }
    for (module, unit) in table.modules.iter().zip(&units.modules) {
        units.units.get_mut(unit.idx())?.modules.push(module.id);
    }
    // The units in dependency order.
    module_ids(r);
    let loops = (0..r.count())
        .map(|_| {
            let file = FileId::from_raw(r.u32());
            let (lo, hi) = (r.u32(), r.u32());
            (Span { file, lo, hi }, r.str().to_owned())
        })
        .collect();
    let decided = Decided {
        package: r.hash(),
        settings: r.hash(),
        contract: (r.u8() != 0).then(|| r.hash()),
        framed: (0..named.len()).map(|_| r.str().to_owned()).collect(),
        inputs: (0..r.count())
            .map(|_| {
                let (number, module) = (r.u32(), r.u32() as usize);
                // Whether a later input sees it.
                r.u8();
                (number, module, r.u8() != 0)
            })
            .collect(),
        answer: Vec::new(),
    };
    // The front stage's part.
    r.blob();
    Some(Graphed {
        deps,
        units,
        named,
        loops,
        decided,
    })
}

fn test_program(r: &mut Reader<'_>, files: &[String]) -> Option<TestProgram> {
    let own = r.u32();
    let keep = ids(r);
    let named = r.u8() == 1;
    let module = r.str().to_owned();
    let name = |at: usize| files.get(at).cloned();
    Some(TestProgram {
        file: if own == u32::MAX {
            None
        } else {
            Some(name(own as usize)?)
        },
        keep: keep.into_iter().map(name).collect::<Option<_>>()?,
        module: named.then_some(module),
        here: r.u8() == 1,
    })
}

/// The programs that a test run of the one package of `table` builds, as `w`,
/// the end of the job, asks (`selfhost/src/modules/test_programs.hd`). `files`
/// is the package's list.
pub(crate) fn test_programs(
    table: &ModuleTable,
    files: &[String],
    store: &dyn CacheStore,
    wanted: &Writer,
    skims: &dyn Fn(&[usize]) -> Vec<Arc<FileSkim>>,
) -> Result<Vec<TestProgram>, String> {
    let job = [b"e", &table.listing[..], &wanted.bytes].concat();
    let mut serve = |_: &str, modules: &[usize]| {
        let mut w = Writer::default();
        for skim in skims(modules) {
            write_facts(&mut w, &skim);
        }
        w.bytes
    };
    answer(store, &job, &mut serve, |r| {
        (0..r.count()).map(|_| test_program(r, files)).collect()
    })
    .map(|(programs, _)| programs)
}
