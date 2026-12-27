//! The first part of a run: from the files of its packages to their modules,
//! the graph of these, and what the settings decide, which hd finds
//! (`selfhost/src/graph/open.hd`). This gives it the packages' files, parses
//! those that it asks for on the run's threads, and reads what it found.
//!
//! What a file's text says of it is kept with those of its source set in one
//! record, under the toolchain and the set's identity
//! (`crates/hd_cache/DESIGN.md` §5.5), whose rows hd reads, trusts and writes
//! (`selfhost/src/modules/skims.hd`). A run whose files are as the last one's
//! reads no text.

use std::sync::Arc;

use hd_base::diag::Code;
use hd_base::wire::{Reader, Writer};
use hd_base::{FileId, Hash128, ModuleId, NotImplemented, Span, Stage, UnitId};
use hd_cache::{CacheStore, EntryKind};
use hd_project::{
    Module, ModuleTable, PackageIn, Role, Scope, ShownRoot, SourceEntry, SourceSet, Unit, role_of,
};

use crate::skims::{FileSkim, FileSkims};
use crate::{Executor, HostPackage, Session, SourceFlags, TestProgram, Texts, par_files, selfhost};

/// Rust std's case conversion of each part of a path that `parts` holds, with
/// a `/` between them (`module.path.unicode-version`).
fn cased(parts: &str) -> Vec<u8> {
    let parts: Vec<_> = parts.split('/').collect();
    let mut w = Writer::default();
    w.len_of(&parts);
    for part in parts {
        w.str(&part.to_lowercase().to_uppercase().to_lowercase());
    }
    w.bytes
}

fn numbers(w: &mut Writer, of: impl ExactSizeIterator<Item = u32>) {
    w.u32(crate::u32_of(of.len()));
    of.for_each(|number| w.u32(number));
}

fn module_ids(r: &mut Reader<'_>) -> Vec<ModuleId> {
    (0..r.count())
        .map(|_| ModuleId::from_raw(r.u32()))
        .collect()
}

/// The records of source sets' skims, under one toolchain.
#[derive(Clone, Copy)]
pub(crate) struct Records<'a> {
    pub store: &'a dyn CacheStore,
    pub toolchain: Hash128,
}

impl Records<'_> {
    /// The key of the record of `sources`, unless it has no identity.
    fn key(self, sources: &dyn SourceSet) -> Option<Hash128> {
        let name = format!("src:{:032x}", sources.identity()?.0);
        Some(hd_cache::depfiles_key(self.toolchain, &name))
    }

    /// The rows of the record at `key`; none on a miss.
    fn read(self, key: Option<Hash128>) -> Vec<u8> {
        let rows = || {
            let key = key?;
            let bytes = self.store.get(EntryKind::Depfiles, &key)?;
            let (h, sections) = hd_cache::decode_entry(&bytes).ok()?;
            let own = h.key == key && h.toolchain == self.toolchain;
            (own && h.layout == crate::LAYOUT).then(|| Some(sections.first()?.1.to_vec()))?
        };
        rows().unwrap_or_default()
    }

    fn write(self, key: Hash128, rows: &[u8]) {
        let bytes = hd_cache::encode_entry(
            EntryKind::Depfiles,
            crate::LAYOUT,
            key,
            self.toolchain,
            0,
            &[(0, 0, rows)],
        );
        self.store.put(EntryKind::Depfiles, &key, &bytes);
    }
}

/// The files of each of `packages`, in the order that its set lists them. A
/// dependency is its library alone, whose test code, executables and tasks are
/// never built (`module.test.code`), so an edit of those changes no key.
fn listing(packages: &[PackageIn<'_>]) -> Vec<Vec<SourceEntry>> {
    let files = |package: &PackageIn<'_>| {
        let mut files = package.sources.list();
        files.retain(|e| package.scope == Scope::All || role_of(&e.path) == Role::Lib);
        files
    };
    packages.iter().map(files).collect()
}

/// The packages, whose files are `files`, as `selfhost/src/modules/listing.hd`
/// reads them.
fn write_packages(w: &mut Writer, packages: &[PackageIn<'_>], files: &[Vec<SourceEntry>]) {
    let requires = |w: &mut Writer, list: &[(String, u16)]| {
        w.len_of(list);
        for (key, package) in list {
            w.str(key);
            w.u32(u32::from(*package));
        }
    };
    w.len_of(packages);
    for (p, files) in packages.iter().zip(files) {
        w.str(p.name);
        w.str(p.identity);
        w.u8(u8::from(p.scope == Scope::Library));
        requires(w, &p.requires);
        w.len_of(&p.entries);
        for entry in &p.entries {
            w.str(entry);
        }
        requires(w, &p.dev_requires);
        w.len_of(files);
        for file in files {
            w.str(&file.path);
        }
        for file in files {
            w.hash(file.stamp);
        }
        w.u8(u8::from(p.sources.identity().is_some()));
        w.u8(u8::from(p.sources.partial()));
    }
}

/// What the graph says of a module.
#[derive(Clone, Debug, Default)]
pub(crate) struct Named {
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

/// What the run's settings and its packages decide before any file is checked
/// (`selfhost/src/modules/settings.hd`).
#[derive(Default)]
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
}

/// What hd found of a run's modules when it opened.
#[derive(Default)]
pub(crate) struct Opened {
    pub table: ModuleTable,
    /// Per module: the modules it depends on, sorted, itself left out.
    pub deps: Vec<Vec<ModuleId>>,
    /// Per module, what its text says, and what the graph does. A module that
    /// the run reads nothing of has the skim of an empty file.
    pub skims: Vec<Arc<FileSkim>>,
    pub named: Vec<Named>,
    /// Each forbidden loop's diagnostic (`module.cycle.siblings`).
    pub loops: Vec<(Span, String)>,
    pub decided: Decided,
    pub skimmed: Skimmed,
}

/// What a run keeps that it had to open.
pub(crate) struct Kept<'a> {
    pub texts: Texts<'a>,
    /// The parses that the run has, and its stages.
    pub files: FileSkims,
    /// The instance of the front stage that has the run's loop, when the run
    /// has several threads.
    pub looping: Option<selfhost::Session>,
}

/// What a run does with the records of its skims.
#[derive(Default)]
pub(crate) struct Skimmed {
    /// Per package, whether its record was there, if the run asked for it.
    recorded: Vec<Option<bool>>,
    /// The records to write, each under its key.
    rows: Vec<(Hash128, Vec<u8>)>,
}

impl Skimmed {
    /// Writes the records that changed. Whether that of `package` was there,
    /// or `None` when the run asked for none.
    pub(crate) fn finish(&self, records: Records<'_>, package: Option<usize>) -> Option<bool> {
        for (key, rows) in &self.rows {
            records.write(*key, rows);
        }
        self.recorded[package?]
    }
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
    /// The input's text, when the build lists only the earlier inputs that it
    /// reaches, so that it does not grow with the session (#2841).
    pub text: Option<Arc<str>>,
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
        optional(w, self.text.as_deref());
    }

    /// What the session keeps of each of the inputs `of`: whether its session
    /// holds the library, and its providers.
    /// Cost: one lookup per number, one text per provider.
    fn held(&self, of: &[u32]) -> Vec<u8> {
        let mut w = Writer::default();
        for number in of {
            let kept = self.session.and_then(|s| s.inputs.get(number));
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
    fn before(&self, number: u32) -> Vec<u8> {
        let mut w = Writer::default();
        let last = self
            .session
            .and_then(|s| s.inputs.range(..number).next_back());
        w.u8(u8::from(last.is_some()));
        if let Some((number, kept)) = last {
            w.u32(*number);
            w.u8(u8::from(kept.lib));
        }
        w.bytes
    }

    /// The answer to `what` about the inputs `of`, for which the session keeps
    /// what each needs.
    fn answer(&self, what: &str, of: &[u32]) -> Vec<u8> {
        let mut w = Writer::default();
        match (what, of) {
            ("held", _) => return self.held(of),
            ("before", [number]) => return self.before(*number),
            ("implements", _) => {
                let impls = self.session.iter().flat_map(|s| &s.impls);
                let impls: Vec<u32> = impls.copied().collect();
                numbers(&mut w, impls.into_iter());
            }
            ("needs", _) => {
                for number in of {
                    let kept = self.session.and_then(|s| s.inputs.get(number));
                    let needs = kept.map_or(&[][..], |kept| &kept.deps);
                    numbers(&mut w, needs.iter().copied());
                }
            }
            // The stage asks for no more of a session.
            _ => return Vec::new(),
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
    /// Of each of the `packages`, what its manifest says of its own host
    /// traits, by lines (1 without a table), then the others.
    /// Cost: linear in the packages and the traits.
    fn write(&self, w: &mut Writer, packages: usize) {
        let hosts = self.hosts.iter().map(|h| (usize::from(h.package), h));
        let hosts = hd_base::btree_map(hosts);
        for p in 0..packages {
            let host = hosts.get(&p);
            w.u8(u8::from(host.is_some()));
            let Some(host) = host else { continue };
            w.str(&host.identity);
            optional(w, host.versioned_source.as_deref());
            w.str(&host.manifest);
            w.u32(host.declarations.as_ref().map_or(1, |table| table.line));
            w.len_of(host.listed());
            for entry in host.listed() {
                w.str(&entry.trait_path);
                w.u32(entry.line);
                optional(w, entry.c.as_deref());
            }
        }
        for on in [self.single_file, self.checked, self.report] {
            w.u8(u8::from(on));
        }
        texts(w, self.profile);
        w.u8(u8::from(self.repl.is_some()));
        if let Some(repl) = &self.repl {
            repl.write(w);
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

/// A run that opens.
pub(crate) struct Opening<'a, 'p> {
    pub packages: &'a [PackageIn<'p>],
    /// The packages' source sets, which the run's texts come from.
    pub sets: &'a [&'p dyn SourceSet],
    pub settings: &'a Settings<'a>,
    pub records: Records<'a>,
    pub executor: Executor,
}

impl<'p> Opening<'_, 'p> {
    /// The modules of the packages, the root package's first and std's last in
    /// a build, and their graph: of what the REPL input of the settings
    /// reaches, or of every module.
    ///
    /// Cost: a job linear in the files, the modules and the uses, one read of
    /// each record, and one parse of each file that no record has.
    ///
    /// # Errors
    /// The stage failed.
    pub(crate) fn open(&self) -> Result<(Opened, Kept<'p>), String> {
        let threads = self.executor.threads();
        let stages = selfhost::Session::holding(threads);
        let looping = (threads > 1).then(|| selfhost::Session::holding(1));
        let listed = listing(self.packages);
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"graph open\n");
        write_packages(&mut job, self.packages, &listed);
        self.settings.write(&mut job, self.packages.len());
        let nothing = Texts::lazy(&[], self.sets);
        let front = looping.as_ref().unwrap_or(&stages);
        let places = job_in(front, job.bytes, &mut |asked| self.answer(asked, &nothing))?;
        let sources = sources(&places, &listed).ok_or_else(|| unread("files"))?;
        let texts = Texts::lazy(&sources, self.sets);
        let files = FileSkims::new(stages, sources.len());
        let front = looping.as_ref().unwrap_or(&files.stages);
        let mut job = parsed_job(&[]);
        let given = loop {
            let step = job_in(front, job, &mut |asked| self.answer(asked, &texts))?;
            let mut r = Reader::new(&step);
            if r.u8() == 0 {
                break step;
            }
            let wanted: Vec<usize> = (0..r.count()).map(|_| r.u32() as usize).collect();
            if wanted.is_empty() || wanted.iter().any(|&m| m >= sources.len()) {
                return Err(unread("files to parse"));
            }
            job = parsed_job(&par_files(self.executor, &wanted, |m| {
                let (package, path) = &sources[m];
                let known = self.sets[usize::from(*package)].precomputed_skim(path);
                let skim = known
                    .or_else(|| Some(Arc::clone(&files.file(m, &texts[m], path).ok()?.skim)))?;
                let mut bytes = Writer::default();
                skim.write(&mut bytes);
                Some(bytes.bytes)
            }));
        };
        let mut r = Reader::new(&given);
        r.u8();
        let read = self.read(&mut r, sources).filter(|_| r.ok() && r.at_end());
        let read = read.ok_or_else(|| unread("modules"))?;
        let modules = u64::try_from(read.table.modules.len()).unwrap_or(u64::MAX);
        hd_base::work::add(hd_base::work::Counter::DiscoveredFiles, modules);
        Ok((
            read,
            Kept {
                texts,
                files,
                looping,
            },
        ))
    }

    /// The answer to what the run asks while it opens
    /// (`selfhost/src/graph/open.hd`).
    fn answer(&self, asked: &[u8], texts: &Texts<'_>) -> Vec<u8> {
        let asked = String::from_utf8_lossy(asked);
        let (what, of) = asked.split_once(' ').unwrap_or((&asked, ""));
        match what {
            "cased" => cased(of),
            "skims" => {
                let set = of.parse().ok().and_then(|p: usize| self.sets.get(p));
                self.records
                    .read(set.and_then(|set| self.records.key(*set)))
            }
            "text" => (of.parse().ok())
                .and_then(|m: usize| (m < texts.len()).then(|| texts[m].as_bytes()))
                .map_or_default(<[u8]>::to_vec),
            "binds" => {
                let mut w = Writer::default();
                let session = self.settings.repl.as_ref().and_then(|repl| repl.session);
                let inputs = session.and_then(|s| s.names.get(of));
                numbers(
                    &mut w,
                    inputs.map_or(&[][..], Vec::as_slice).iter().copied(),
                );
                w.bytes
            }
            _ => {
                let of: Vec<u32> = of.split(' ').filter_map(|n| n.parse().ok()).collect();
                match &self.settings.repl {
                    Some(repl) => repl.answer(what, &of),
                    // No session: nothing is kept of any input.
                    None => vec![0; of.len()],
                }
            }
        }
    }

    /// What `Opened.write` of `selfhost/src/graph/open.hd` gave of the modules
    /// whose files are `sources`.
    fn read(&self, r: &mut Reader<'_>, sources: Vec<(u16, String)>) -> Option<Opened> {
        let mut found = Opened::default();
        let table = &mut found.table;
        table.packages = self.packages.iter().map(|p| p.name.to_owned()).collect();
        table.identities = self
            .packages
            .iter()
            .map(|p| p.identity.to_owned())
            .collect();
        for _ in 0..r.count() {
            table.roots.push(r.str().to_owned());
            found.skimmed.recorded.push(match r.u8() {
                0 => None,
                had => Some(had == 2),
            });
        }
        let empty = Arc::new(FileSkim::empty());
        for (m, (package, _)) in sources.iter().enumerate() {
            let id = ModuleId::from_raw(crate::u32_of(m));
            table.files.push(r.str().to_owned());
            let path = r.str().to_owned();
            let role = match r.u8() {
                0 => Role::Lib,
                1 => Role::Exe,
                2 => Role::Test,
                _ => Role::Task,
            };
            let open = r.u8() != 0;
            let unit = UnitId::from_raw(r.u32());
            let above = Some(r.u32()).filter(|&m| m != u32::MAX);
            found.named.push(Named {
                library: module_ids(r),
                tests: module_ids(r),
                open,
                above: above.map(ModuleId::from_raw),
            });
            found.deps.push(module_ids(r));
            found.decided.framed.push(r.str().to_owned());
            let skim = r.blob();
            found.skims.push(if skim.is_empty() {
                Arc::clone(&empty)
            } else {
                let mut skim = Reader::new(skim);
                Arc::new(FileSkim::read(&mut skim))
            });
            table.by_path.entry(path.clone()).or_insert(id);
            table.modules.push(Module {
                id,
                file: FileId::from_raw(id.raw()),
                package: *package,
                path,
                role,
                unit,
            });
        }
        table.sources = sources;
        for u in 0..r.count() {
            table.units.push(Unit {
                id: UnitId::from_raw(crate::u32_of(u)),
                path: r.str().to_owned(),
                package: u16::try_from(r.u32()).ok()?,
                modules: Vec::new(),
            });
        }
        for module in &table.modules {
            table
                .units
                .get_mut(module.unit.idx())?
                .modules
                .push(module.id);
        }
        for _ in 0..r.count() {
            let file = FileId::from_raw(r.u32());
            let code = Code::from_name(r.str())?;
            table.problems.push((file, code, r.str().to_owned()));
        }
        for _ in 0..r.count() {
            let package = u16::try_from(r.u32()).ok()?;
            table.outside.push((package, r.str().to_owned()));
        }
        for _ in 0..r.count() {
            table.shown_roots.push(ShownRoot {
                root: r.str().to_owned(),
                ident: r.str().to_owned(),
                key: (r.u8() != 0).then(|| r.str().to_owned()),
            });
        }
        for _ in 0..r.count() {
            table.package_cycles.push(r.str().to_owned());
        }
        for _ in 0..r.count() {
            let file = FileId::from_raw(r.u32());
            let (lo, hi) = (r.u32(), r.u32());
            found
                .loops
                .push((Span { file, lo, hi }, r.str().to_owned()));
        }
        let decided = &mut found.decided;
        decided.package = r.hash();
        decided.settings = r.hash();
        decided.contract = (r.u8() != 0).then(|| r.hash());
        decided.inputs = (0..r.count())
            .map(|_| (r.u32(), r.u32() as usize, r.u8() != 0))
            .collect();
        for _ in 0..r.count() {
            let set = self.sets.get(r.u32() as usize)?;
            let rows = r.blob().to_vec();
            found.skimmed.rows.push((self.records.key(*set)?, rows));
        }
        Some(found)
    }
}

/// The job that gives the loop the skims it asked for, of a file whose own
/// parse reports a stop none. Cost: one allocation of its size, since those of
/// std are a megabyte.
fn parsed_job(skims: &[Option<Vec<u8>>]) -> Vec<u8> {
    const HEAD: &[u8] = b"graph parsed\n";
    let size: usize = skims.iter().flatten().map(|skim| 4 + skim.len()).sum();
    let mut job = Writer {
        bytes: Vec::with_capacity(HEAD.len() + 4 + skims.len() + size),
    };
    job.bytes.extend_from_slice(HEAD);
    job.len_of(skims);
    for skim in skims {
        job.u8(u8::from(skim.is_some()));
        if let Some(skim) = skim {
            job.blob(skim);
        }
    }
    job.bytes
}

/// The answer to `job` of the front stage, whose requests `ask` answers.
fn job_in(
    front: &selfhost::Session,
    job: Vec<u8>,
    ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<Vec<u8>, String> {
    let done = front.hold().and_then(|mut i| {
        i.does(job, ask, |why| {
            let what = format!("the front stage failed on the graph of a run: {why}");
            NotImplemented::bug(Stage::UnitGraph, what)
        })
    });
    done.map_err(|stop| stop.what)
}

fn unread(what: &str) -> String {
    let what = format!("the {what} of a run do not read");
    NotImplemented::bug(Stage::UnitGraph, what).what
}

/// Of each module, its package and its file there, from its place in the
/// packages' lists.
fn sources(places: &[u8], listed: &[Vec<SourceEntry>]) -> Option<Vec<(u16, String)>> {
    let mut r = Reader::new(places);
    let sources = (0..r.count())
        .map(|_| {
            let (package, at) = (r.u32(), r.u32() as usize);
            let files = listed.get(package as usize)?;
            Some((u16::try_from(package).ok()?, files.get(at)?.path.clone()))
        })
        .collect::<Option<_>>()?;
    (r.ok() && r.at_end()).then_some(sources)
}

/// The jobs of the `lex` stage about one package, which a tool asks before it
/// builds any (`selfhost/src/modules/job.hd`), over its last run's record.
pub(crate) struct Tool<'a> {
    pub package: &'a str,
    pub sources: &'a dyn SourceSet,
    pub records: Records<'a>,
}

impl Tool<'_> {
    /// The answer to the job `what`, whose own part is `rest`, as `read` takes
    /// it, with the paths of the package's files. Writes the record again when
    /// the files changed.
    ///
    /// # Errors
    /// The stage failed.
    fn answer<T>(
        &self,
        what: u8,
        rest: &[u8],
        read: impl FnOnce(&mut Reader<'_>, &[SourceEntry]) -> Option<T>,
    ) -> Result<T, String> {
        let alone = [PackageIn {
            name: self.package,
            identity: self.package,
            sources: self.sources,
            scope: Scope::All,
            requires: Vec::new(),
            entries: Vec::new(),
            dev_requires: Vec::new(),
        }];
        let files = listing(&alone);
        let key = self.records.key(self.sources);
        let mut job = Writer::default();
        job.u8(what);
        write_packages(&mut job, &alone, &files);
        job.bytes.extend_from_slice(rest);
        let answer = hd_base::syntax::modules(&job.bytes, &mut |asked| {
            let asked = String::from_utf8_lossy(asked);
            let (what, of) = asked.split_once(' ').unwrap_or((&asked, ""));
            match what {
                "cased" => cased(of),
                "skims" => self.records.read(key),
                // Empty when it cannot be read.
                _ => (of.parse().ok())
                    .and_then(|k: usize| self.sources.read(&files[0].get(k)?.path))
                    .map_or_default(|text| {
                        String::from_utf8_lossy(&text).into_owned().into_bytes()
                    }),
            }
        })?;
        let mut r = Reader::new(&answer);
        let found = read(&mut r, &files[0]);
        let rows: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
        let found = found.filter(|_| r.ok() && r.at_end());
        let found = found.ok_or_else(|| unread("package"))?;
        if let Some(key) = key {
            for rows in &rows {
                self.records.write(key, rows);
            }
        }
        Ok(found)
    }

    /// What each file says that a tool asks.
    pub(crate) fn flags(&self) -> Result<Vec<SourceFlags>, String> {
        self.answer(b'f', &[], |r, files| {
            let flags = |r: &mut Reader<'_>| {
                Some(SourceFlags {
                    path: files.get(r.u32() as usize)?.path.clone(),
                    tests_block: r.u8() != 0,
                    fences: r.u8() != 0,
                    doc_includes: r.u8() != 0,
                })
            };
            (0..r.count()).map(|_| flags(r)).collect()
        })
    }

    /// The programs that a test run builds, as `wanted` asks
    /// (`selfhost/src/modules/test_programs.hd`).
    pub(crate) fn test_programs(&self, wanted: &Writer) -> Result<Vec<TestProgram>, String> {
        self.answer(b'e', &wanted.bytes, |r, files| {
            (0..r.count()).map(|_| test_program(r, files)).collect()
        })
    }
}

fn test_program(r: &mut Reader<'_>, files: &[SourceEntry]) -> Option<TestProgram> {
    let own = r.u32();
    let keep: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
    let named = r.u8() == 1;
    let module = r.str().to_owned();
    let name = |at: u32| Some(files.get(at as usize)?.path.clone());
    Some(TestProgram {
        file: if own == u32::MAX {
            None
        } else {
            Some(name(own)?)
        },
        keep: keep.into_iter().map(name).collect::<Option<_>>()?,
        module: named.then_some(module),
        here: r.u8() == 1,
    })
}
