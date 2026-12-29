//! The jobs about the entry points of the root package's modules
//! (`selfhost/src/check/entries.hd`): which test cases a run has, and which
//! capabilities a manifest must grant. Each reads what the checks say of the
//! modules, section 4 of their `check` entries.

use hd_base::wire::{Reader, Writer};
use hd_base::{NotImplemented, Stage};

use crate::diagnostics::{Diag, decode};
use crate::modules::optional as text;
use crate::{Goal, Run, TestCase};

/// The file of a test case, and how a manifest names a capability that it
/// needs.
pub type CaseNeed = (String, Vec<String>);

/// A test case of the plan, with its module and its body's item there.
#[derive(Clone)]
pub(crate) struct Planned {
    pub(crate) module: usize,
    pub(crate) item: String,
    pub(crate) case: TestCase,
}

fn optional(r: &mut Reader<'_>) -> Option<String> {
    (r.u8() == 1).then(|| r.str().to_owned())
}

impl Run<'_> {
    fn entries_list<T>(
        &self,
        job: Vec<u8>,
        first: impl FnOnce(&mut Reader<'_>),
        mut read: impl FnMut(&mut Reader<'_>) -> T,
    ) -> Option<Vec<T>> {
        let answer = self.stage(Stage::PackageResult, self.package_job("entries", job))?;
        let mut r = Reader::new(&answer);
        first(&mut r);
        let all = (0..r.count()).map(|_| read(&mut r)).collect();
        if r.ok() && r.at_end() {
            return Some(all);
        }
        let bug = NotImplemented::bug(
            Stage::PackageResult,
            "what the entry points are does not read",
        );
        self.stage(Stage::PackageResult, Err(bug))
    }

    /// The test plan (§19.2): every registration of the modules the goal
    /// selects, in the order of modules, then source. Its running cases have
    /// their numbers in the programs that the link split them into, if it did.
    pub(crate) fn test_plan(&self) -> Vec<Planned> {
        let counts = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
        let made = || self.planned(counts).unwrap_or_default();
        if counts.is_empty() {
            self.plan.get_or_init(made).clone()
        } else {
            made()
        }
    }

    fn planned(&self, counts: &[u32]) -> Option<Vec<Planned>> {
        let Goal::Tests { module, filter } = &self.goal else {
            return None;
        };
        if !self.any_cases.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"plan\n");
        text(&mut job, module.as_deref());
        text(&mut job, filter.as_deref());
        job.len_of(counts);
        for count in counts {
            job.u32(*count);
        }
        self.entries_list(
            job.bytes,
            |_| (),
            |r| {
                let module = r.u32() as usize;
                let line = r.u32();
                let (name, kind) = (r.str().to_owned(), r.str().to_owned());
                let item = r.str().to_owned();
                let (ignore, expect_panic) = (optional(r), optional(r));
                let run = (r.u8() == 1).then(|| (r.u32(), r.u32()));
                let chunk = r.u32();
                let case = TestCase {
                    module: self
                        .table
                        .modules
                        .get(module)
                        .map_or_default(|m| m.path.clone()),
                    file: self.table.files.get(module).cloned().unwrap_or_default(),
                    line,
                    name,
                    kind,
                    ignore,
                    expect_panic,
                    run,
                    chunk,
                };
                Planned { module, item, case }
            },
        )
    }

    /// What the root package's entry points need of the host, on cold and warm
    /// runs alike, when a manifest has `grants`: the report of each need that
    /// it does not list, and for each need of a test case the case's file and
    /// how a manifest names it.
    pub(crate) fn needs(&self, grants: Option<&[Vec<String>; 2]>) -> (Vec<Diag>, Vec<CaseNeed>) {
        let Some(tables) = grants else {
            return Default::default();
        };
        if !self.any_entries.load(std::sync::atomic::Ordering::Relaxed) {
            return Default::default();
        }
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"needs\n");
        job.u8(1);
        for keys in tables {
            job.len_of(keys);
            for key in keys {
                job.str(key);
            }
        }
        let mut reports = None;
        let found = self
            .entries_list(
                job.bytes,
                |r| reports = decode(r.blob()),
                |r| {
                    let module = r.u32() as usize;
                    let names = (0..r.count()).map(|_| r.str().to_owned()).collect();
                    let file = self.table.files.get(module).cloned().unwrap_or_default();
                    (file, names)
                },
            )
            .unwrap_or_default();
        (reports.unwrap_or_default(), found)
    }
}
