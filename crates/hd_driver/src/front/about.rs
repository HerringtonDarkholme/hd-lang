//! What the compiler has of a run when its loop starts, of which the front
//! stage makes what the run is about (`selfhost/src/graph/about.hd`): the goal
//! and settings, what the jobs about the modules answered, what the skims say,
//! and what earlier builds of the process left. Every other instance of the run
//! gets the project that the loop made ([`Run::project`]).

use super::{Goal, Hash128, Run, Writer, u32_of};
use crate::ide::Ask;
use crate::modules::{optional, texts};

/// The settings and the facts of a module that the project has as flags
/// (`selfhost/src/graph/project.hd`).
const INTERFACES: u32 = 2;
const VERIFY: u32 = 4;
const LEAVES: u32 = 256;
const LINTS: u32 = 512;
const WASM64: u32 = 1024;
const HAS_TESTS: u32 = 4;
const DERIVES: u32 = 8;
const QUERIED: u32 = 1024;
const PRINTED: u32 = 16384;
const MARKED: u32 = 32768;

/// No module.
const NONE: u32 = u32::MAX;

fn flags(of: &[(u32, bool)]) -> u32 {
    of.iter().filter(|(_, on)| *on).map(|(flag, _)| flag).sum()
}

fn perhaps(w: &mut Writer, hash: Option<Hash128>) {
    w.u8(u8::from(hash.is_some()));
    if let Some(hash) = hash {
        w.hash(hash);
    }
}

/// The number of a goal, and the modules that it names.
fn goal(goal: &Goal) -> (u8, &[String]) {
    match goal {
        Goal::Program { entry } | Goal::Scenario { entry, .. } => (0, std::slice::from_ref(entry)),
        Goal::Engine => (1, &[]),
        Goal::Fixture { modules } => (2, modules),
        Goal::Tests { .. } => (3, &[]),
        Goal::CheckTests => (4, &[]),
        Goal::Analyze => (5, &[]),
        Goal::ReplInput { .. } => (6, &[]),
    }
}

impl Run<'_> {
    /// What each instance reads of the run's modules (`Project` of
    /// `selfhost/src/graph/project.hd`), of which nothing changes: a job names
    /// its modules by their places. Empty when the loop did not start.
    pub(crate) fn project(&self) -> Vec<u8> {
        self.project.get().cloned().unwrap_or_default()
    }

    /// The job that starts the loop. Cost: linear in the modules and the edges.
    pub(super) fn about(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes.extend_from_slice(b"graph start\n");
        w.u32(flags(&[
            (INTERFACES, self.metadata_only),
            (VERIFY, self.verify_tir),
            (LEAVES, self.reusing.is_some()),
            (LINTS, self.lints.is_some()),
            (WASM64, self.pool.usize_bits() == 64),
        ]));
        let (goal, modules) = goal(&self.goal);
        w.u8(goal);
        w.len_of(modules);
        for module in modules {
            w.str(module);
        }
        w.u8(u8::from(self.body_fuel.is_some()));
        if let Some(steps) = self.body_fuel {
            w.u64(steps);
        }
        texts(&mut w, self.check_roots.as_deref());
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
        texts(&mut w, self.profile.as_deref());
        w.hash(self.toolchain);
        w.blob(&self.table.listing);
        w.blob(&self.table.answer);
        w.blob(&self.decided.answer);
        self.write_packages(&mut w);
        for m in 0..self.table.modules.len() {
            let file = &self.skim_of(m).file;
            w.u32(file.len);
            for hash in [
                file.source_hash,
                file.token_hash,
                file.api_text_hash,
                file.doc_hash,
                file.template_text_hash,
            ] {
                w.hash(hash);
            }
            w.u32(flags(&[
                (HAS_TESTS, file.has_tests_block),
                (DERIVES, file.derives),
                (QUERIED, self.queried(m)),
                (PRINTED, self.renders_module(m)),
                (MARKED, file.host_marker),
            ]));
            let public = file.public_main.map(|at| (at, true));
            let main = public.or_else(|| file.private_main.map(|at| (at, false)));
            w.u8(u8::from(main.is_some()));
            if let Some(((lo, hi), public)) = main {
                w.u32(lo);
                w.u32(hi);
                w.u8(u8::from(public));
            }
        }
        let repl = self.repl_inputs();
        for m in [repl.lib, repl.input] {
            w.u32(m.map_or(NONE, u32_of));
        }
        w.len_of(&repl.sorted);
        for &(number, m) in &repl.sorted {
            w.u32(number);
            w.u32(u32_of(m));
            w.u8(u8::from(!repl.failed.contains(&number)));
            w.u8(u8::from(repl.with_lib[m]));
        }
        self.write_left(&mut w);
        w.bytes
    }

    /// Of each package: whether it was fetched, what its records are, and what
    /// its manifest says of its own host traits, by lines (1 without a table).
    fn write_packages(&self, w: &mut Writer) {
        let owners = self.host_packages.iter();
        let owners = hd_base::btree_map(owners.map(|h| (usize::from(h.package), h)));
        for p in 0..self.table.packages.len() {
            w.u8(u8::from(self.fetched[p]));
            w.u8(u8::from(self.rows.partial(p)));
            w.hash(self.rows.unit_record(p));
            let host = owners.get(&p);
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
    }

    /// The interfaces of the units that the session keeps built, and those that
    /// an earlier build of the process left.
    fn write_left(&self, w: &mut Writer) {
        let kept: Vec<_> = (self.iface.iter().enumerate())
            .filter_map(|(u, held)| Some((u, held.get()?.as_ref()?)))
            .collect();
        w.len_of(&kept);
        for (u, held) in kept {
            w.u32(u32_of(u));
            w.hash(held.deep);
            w.blob(held.digest());
        }
        w.len_of(&self.left);
        for (own, left) in &self.left {
            w.hash(*own);
            w.hash(left.read);
            w.u32(u32_of(left.row.len()));
            perhaps(w, left.header.as_ref().map(|(key, _)| *key));
            w.u32(u32_of(left.header.as_ref().map_or(0, |(_, row)| row.len())));
            w.blob(&left.note);
        }
    }
}
