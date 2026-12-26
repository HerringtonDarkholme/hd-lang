//! What the front stage reads of the run's modules (`Project` of
//! `selfhost/src/graph/project.hd`), of which nothing changes during the run.
//! The loop reads it once, and so does each instance that runs jobs; a job then
//! names its modules by their places.

use super::graph::{NONE, flags, places};
use super::{Goal, Role, Run, SkimOut, Writer, language_modules, u32_of};
use crate::ide::Ask;

/// The host capability traits of the run's profile, as paths.
pub(crate) struct Hosts {
    /// Those that an entry module may name. The first [`Hosts::runtime`] are
    /// the runtime's own, which the test runner binds for an integration test.
    pub(crate) profile: Vec<String>,
    pub(crate) runtime: usize,
    /// The traits that cross to the host, by the paths of their declarations.
    pub(crate) bound: Vec<String>,
    /// Those of the packages' `[host]` tables, each with the C library that
    /// provides it.
    pub(crate) provided: Vec<(String, Option<String>)>,
}

/// The settings of a run.
mod run_is {
    pub(super) const ANALYZE: u32 = 1;
    pub(super) const INTERFACES: u32 = 2;
    pub(super) const VERIFY: u32 = 4;
    pub(super) const FIXTURE: u32 = 8;
    pub(super) const TESTS: u32 = 16;
    pub(super) const PROGRAM: u32 = 32;
    pub(super) const NARROWED: u32 = 64;
    pub(super) const SUPPLIED_STD: u32 = 128;
    pub(super) const LEAVES: u32 = 256;
    pub(super) const LINTS: u32 = 512;
    pub(super) const WASM64: u32 = 1024;
}

/// What is true of a module.
mod module_is {
    pub(super) const ENTRY: u32 = 1;
    pub(super) const ENTERED: u32 = 2;
    pub(super) const HAS_TESTS: u32 = 4;
    pub(super) const DERIVES: u32 = 8;
    pub(super) const BROKEN_USE: u32 = 16;
    pub(super) const READ: u32 = 32;
    pub(super) const ROOT: u32 = 64;
    pub(super) const USABLE: u32 = 128;
    pub(super) const TEST: u32 = 256;
    pub(super) const PUBLISHED: u32 = 512;
    pub(super) const QUERIED: u32 = 1024;
    pub(super) const INTEGRATION: u32 = 2048;
    pub(super) const EXECUTABLE: u32 = 4096;
    pub(super) const TASK: u32 = 8192;
    pub(super) const PRINTED: u32 = 16384;
    pub(super) const MARKED: u32 = 32768;
}

/// What a manifest says of its package's own host traits: the package's
/// identity, its versioned source, the manifest, the table's line (1 without
/// one), and each trait that it lists, with its line and its C library.
fn write_owner(w: &mut Writer, host: Option<&crate::HostPackage>) {
    w.u8(u8::from(host.is_some()));
    let Some(host) = host else { return };
    w.str(&host.identity);
    optional(w, host.versioned_source.as_deref());
    w.str(&host.manifest);
    let table = host.declarations.as_ref();
    w.u32(table.map_or(1, |table| table.line));
    let listed = table.and_then(|table| table.providers.as_deref());
    let listed = listed.unwrap_or_default();
    w.len_of(listed);
    for entry in listed {
        w.str(&entry.trait_path);
        w.u32(entry.line);
        optional(w, entry.c.as_deref());
    }
}

fn optional(w: &mut Writer, text: Option<&str>) {
    w.u8(u8::from(text.is_some()));
    if let Some(text) = text {
        w.str(text);
    }
}

fn listed<'a>(w: &mut Writer, of: impl IntoIterator<Item = &'a String>) {
    let of: Vec<_> = of.into_iter().collect();
    w.len_of(&of);
    for path in of {
        w.str(path);
    }
}

impl Run<'_> {
    /// What the front stage reads as `read_project`. Cost: linear in the
    /// modules and the edges, once a run.
    pub(crate) fn project(&self) -> &[u8] {
        self.project.get_or_init(|| self.write_project())
    }

    fn write_project(&self) -> Vec<u8> {
        let mut w = Writer::default();
        let analyze = self.analyze();
        let roots = self.check_roots.as_ref().filter(|_| analyze);
        w.u32(flags(&[
            (run_is::ANALYZE, analyze),
            (run_is::INTERFACES, self.metadata_only),
            (run_is::VERIFY, self.verify_tir),
            (run_is::FIXTURE, matches!(self.goal, Goal::Fixture { .. })),
            (
                run_is::TESTS,
                matches!(self.goal, Goal::Tests { .. } | Goal::CheckTests),
            ),
            (run_is::PROGRAM, self.one_entry().is_some()),
            (run_is::NARROWED, roots.is_some()),
            (run_is::SUPPLIED_STD, self.package != "std"),
            (run_is::LEAVES, self.reusing.is_some()),
            (run_is::LINTS, self.lints.is_some()),
            (run_is::WASM64, self.pool.usize_bits() == 64),
        ]));
        w.u8(u8::from(self.body_fuel.is_some()));
        if let Some(steps) = self.body_fuel {
            w.u64(steps);
        }
        w.len_of(&self.table.packages);
        let roots_of = self.table.roots.iter().zip(&self.table.packages);
        let owners = self.host_packages.iter();
        let owners = hd_base::btree_map(owners.map(|h| (usize::from(h.package), h)));
        for (p, ((root, name), uses)) in roots_of.zip(&self.table.uses).enumerate() {
            w.str(root);
            w.str(name);
            w.len_of(&uses.deps);
            for (name, root) in &uses.deps {
                w.str(name);
                w.str(root);
            }
            w.len_of(&uses.dev);
            for (name, root, back) in &uses.dev {
                w.str(name);
                w.str(root);
                w.u8(u8::from(*back));
            }
            write_owner(&mut w, owners.get(&p).copied());
        }
        w.len_of(&self.table.modules);
        for m in 0..self.table.modules.len() {
            self.write_module(&mut w, m, roots);
        }
        w.len_of(&self.table.units);
        for unit in &self.table.units {
            let u = unit.id.idx();
            w.str(&unit.path);
            w.u32(unit.package.into());
            places(&mut w, unit.modules.iter().map(|m| m.idx()));
            places(&mut w, self.graph.uses[u].iter().map(|v| v.idx()));
            let namespace = self.graph.namespaces.get(u).copied().unwrap_or(false);
            w.u8(u8::from(namespace));
        }
        places(&mut w, language_modules(&self.table));
        let repl = self.repl_inputs();
        w.u32(repl.lib.map_or(NONE, u32_of));
        w.len_of(&repl.sorted);
        for &(number, m) in &repl.sorted {
            w.u32(number);
            w.u32(u32_of(m));
            w.u8(u8::from(!repl.failed.contains(&number)));
            w.u8(u8::from(repl.with_lib[m]));
        }
        listed(&mut w, &self.hosts.profile);
        w.u32(u32_of(self.hosts.runtime));
        let declared = |path: &&String| {
            (path.rsplit_once('.')).is_some_and(|(at, _)| self.table.module(at).is_some())
        };
        listed(&mut w, self.hosts.bound.iter().filter(declared));
        w.len_of(&self.hosts.provided);
        for (path, library) in &self.hosts.provided {
            w.str(path);
            w.str(library.as_deref().unwrap_or("-"));
        }
        let (asks, offset) = match &self.query {
            None => (0, 0),
            Some(q) => match q.ask {
                Ask::Complete => (1, q.offset),
                Ask::Refers | Ask::Annotate => (2, 0),
                Ask::Uses => (3, 0),
            },
        };
        w.u8(asks);
        w.u32(offset);
        w.bytes
    }

    fn write_module(&self, w: &mut Writer, m: usize, roots: Option<&Vec<String>>) {
        let module = &self.table.modules[m];
        let SkimOut { file, names } = self.skim_of(m);
        let shown = &self.table.files[module.file.idx()];
        let source = &self.table.sources[m].1;
        w.str(&module.path);
        w.str(source);
        w.str(shown);
        w.u32(module.package.into());
        w.u32(module.unit.raw());
        let read = self.reached.as_ref().is_none_or(|reached| reached[m]);
        let integration =
            module.role == Role::Test && hd_project::Root::of(source).0 == hd_project::Root::Test;
        w.u32(flags(&[
            (module_is::ENTRY, self.entry_module(m)),
            (module_is::ENTERED, self.runs_entry_behavior(m)),
            (module_is::HAS_TESTS, file.has_tests_block),
            (module_is::DERIVES, file.derives),
            (module_is::BROKEN_USE, names.broken),
            (module_is::READ, read),
            (
                module_is::ROOT,
                roots.is_some_and(|roots| roots.contains(shown)),
            ),
            (module_is::USABLE, !module.entry),
            (module_is::TEST, module.role == Role::Test),
            (module_is::PUBLISHED, module.published),
            (module_is::QUERIED, self.queried(m)),
            (module_is::INTEGRATION, integration),
            (module_is::EXECUTABLE, module.role == Role::Exe),
            (module_is::TASK, module.role == Role::Task),
            (module_is::PRINTED, self.renders_module(m)),
            (module_is::MARKED, file.host_marker),
        ]));
        w.hash(file.source_hash);
        w.str(&module.base);
        w.str(&module.floor);
        w.u8(module.access as u8);
        let prints = self.printed_module(&module.path);
        optional(w, (prints != module.path).then_some(prints.as_str()));
        let public = file.public_main.map(|at| (at, 1));
        let main = public.or_else(|| file.private_main.map(|at| (at, 0)));
        w.u8(u8::from(main.is_some()));
        if let Some(((lo, hi), public)) = main {
            w.u32(lo);
            w.u32(hi);
            w.u8(public);
        }
        places(w, names.library.iter().map(|m| m.idx()));
        places(w, names.tests.iter().map(|m| m.idx()));
    }
}
