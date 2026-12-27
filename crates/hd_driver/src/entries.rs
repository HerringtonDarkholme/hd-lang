//! The jobs about the entry points of the root package's modules
//! (`selfhost/src/check/entries.hd`): which test cases a run has, and which
//! capabilities a manifest must grant. Each reads what the checks say of the
//! modules, section 4 of their `check` entries.

use std::borrow::Cow;

use hd_base::wire::{Reader, Writer};
use hd_base::{NotImplemented, Stage, StageResult};

use crate::diagnostics::{Diag, decode};
use crate::{Goal, Run, TestCase, u32_of};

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

fn text(w: &mut Writer, text: Option<&str>) {
    w.u8(u8::from(text.is_some()));
    if let Some(text) = text {
        w.str(text);
    }
}

impl Run<'_> {
    /// The modules with an entry point that `of` takes, each with its section.
    fn with_entries(&self, of: impl Fn(usize) -> bool) -> Vec<(usize, &[u8])> {
        let sections = self.starts.iter().enumerate();
        sections
            .filter_map(|(m, section)| {
                let section = &**section.get()?;
                // Two counts of zero are a module without one.
                let some = section.iter().any(|byte| *byte != 0);
                (some && self.table.modules[m].package == 0 && of(m)).then_some((m, section))
            })
            .collect()
    }

    /// Runs the job `head` about the entry points of `modules`, whose answer
    /// is what `first` reads, and then a list that `read` reads one of at a
    /// time.
    fn entries_job<T>(
        &self,
        head: Writer,
        modules: &[(usize, &[u8])],
        first: impl FnOnce(&mut Reader<'_>),
        read: impl FnMut(&mut Reader<'_>) -> T,
    ) -> StageResult<Vec<T>> {
        let mut job = head;
        job.len_of(modules);
        for (m, section) in modules {
            job.u32(u32_of(*m));
            job.blob(section);
        }
        let mut instance = self.files.stages.hold(None, None)?;
        let answer = self.answering(&mut instance, |instance, serve| {
            instance.package("entries", job.bytes, serve)
        })?;
        let mut r = Reader::new(&answer);
        first(&mut r);
        let mut read = read;
        let all = (0..r.count()).map(|_| read(&mut r)).collect();
        if r.ok() && r.at_end() {
            return Ok(all);
        }
        let what = "what the entry points are does not read";
        Err(NotImplemented::bug(Stage::PackageResult, what))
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
        let mut modules = self.with_entries(|_| true);
        // A section starts with the count of its test cases.
        modules.retain(|(_, section)| Reader::new(section).u32() != 0);
        if modules.is_empty() {
            return None;
        }
        let mut head = Writer::default();
        head.bytes.extend_from_slice(b"plan\n");
        text(&mut head, module.as_deref());
        text(&mut head, filter.as_deref());
        head.len_of(counts);
        for count in counts {
            head.u32(*count);
        }
        head.len_of(&modules);
        for (m, _) in &modules {
            let newlines = self.newlines(*m);
            head.len_of(&newlines);
            for at in &*newlines {
                head.u32(*at);
            }
        }
        let plan = self.entries_job(
            head,
            &modules,
            |_| (),
            |r| {
                let module = r.u32() as usize;
                let line = r.u32();
                let (name, kind) = (r.str().to_owned(), r.str().to_owned());
                let item = r.str().to_owned();
                let (ignore, expect_panic) = (optional(r), optional(r));
                let run = (r.u8() == 1).then(|| (r.u32(), r.u32()));
                let chunk = r.u32();
                let path = self.table.modules.get(module).map(|m| m.path.clone());
                let case = TestCase {
                    module: path.unwrap_or_default(),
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
        );
        self.stage(Stage::PackageResult, plan)
    }

    /// Where the lines of module `m`'s file end. The skim of a file that calls a
    /// registration function by its own name says so; only one that renames it
    /// is read.
    fn newlines(&self, m: usize) -> Cow<'_, [u32]> {
        if let Some(lines) = &self.skim_of(m).file.newlines {
            return Cow::Borrowed(lines);
        }
        let ends = self.texts[m].bytes().enumerate();
        ends.filter(|(_, byte)| *byte == b'\n')
            .map(|(at, _)| u32_of(at))
            .collect()
    }

    /// What the root package's entry points need of the host, on cold and warm
    /// runs alike, when a manifest has `grants`: the report of each need that
    /// it does not list, and for each need of a test case the case's file and
    /// how a manifest names it.
    pub(crate) fn needs(&self, grants: Option<&[Vec<String>; 2]>) -> (Vec<Diag>, Vec<CaseNeed>) {
        let Some(tables) = grants else {
            return Default::default();
        };
        let sound = |m: usize| {
            let checked = self.check[m].get().and_then(Option::as_ref);
            checked.is_some_and(|checked| !checked.has_errors())
        };
        let modules = self.with_entries(sound);
        if modules.is_empty() {
            return Default::default();
        }
        let mut head = Writer::default();
        head.bytes.extend_from_slice(b"needs\n");
        head.u8(1);
        for keys in tables {
            head.len_of(keys);
            for key in keys {
                head.str(key);
            }
        }
        let mut reports = None;
        let first = |r: &mut Reader<'_>| reports = decode(r.blob());
        let found = self.entries_job(head, &modules, first, |r| {
            let module = r.u32() as usize;
            let names = (0..r.count()).map(|_| r.str().to_owned()).collect();
            let file = self.table.files.get(module).cloned();
            (file.unwrap_or_default(), names)
        });
        let found = self.stage(Stage::PackageResult, found).unwrap_or_default();
        (reports.unwrap_or_default(), found)
    }
}
