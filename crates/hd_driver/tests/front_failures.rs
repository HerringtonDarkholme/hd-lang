//! A front stage with a bug ends a run with an internal error that names
//! what it was doing: nothing stands in for it (`hd_driver::selfhost`).
//!
//! A process installs its stages once, so these tests are a binary of their
//! own, whose stage does what the running test chose.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::Hash128;
use hd_driver::selfhost::{self, Front, Given, StageRunner};
use hd_driver::{Goal, Packages, build_packages};
use hd_project::MemorySources;
use hd_stages::Program;

/// What the front stage does wrong.
#[derive(Clone, Copy)]
enum Bug {
    /// It gives no column of the file whose text the job asked for.
    GivesNothing,
    Stops,
    /// Each unit's interface names an item of `std.http`, which the package
    /// does not reach (`Run::out_of_order`).
    OutOfOrder,
}

static BUG: Mutex<Bug> = Mutex::new(Bug::GivesNothing);
/// One test at a time: they share [`BUG`].
static RUNNING: Mutex<()> = Mutex::new(());

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Buggy;

struct BuggyFront(Box<dyn Front>);

impl StageRunner for Buggy {
    fn front(&self) -> Result<Box<dyn Front>, String> {
        let (stage, _) = hd_stages::testing::front();
        Ok(Box::new(BuggyFront(stage.front()?)))
    }

    fn emit(&self, _: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        unreachable!("no test selects `emit`")
    }

    fn opt(&self, _: Vec<u8>) -> Result<Box<dyn Front>, String> {
        unreachable!("no test selects `opt`")
    }

    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        unreachable!("the driver runs no `{}` program", program.name())
    }
}

impl Front for BuggyFront {
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        let bug = *locked(&BUG);
        match (bug, given) {
            (Bug::GivesNothing, given) => Ok(given),
            (Bug::Stops, _) => Err("no job for me".to_owned()),
            (Bug::OutOfOrder, Given::Unit(mut columns)) => {
                serve(b"deep std.http");
                for column in &mut columns[..13] {
                    *column = Some(vec![0]);
                }
                Ok(Given::Unit(columns))
            }
            (Bug::OutOfOrder, given) => self.0.run(job, given, serve),
        }
    }
}

/// What a check of an empty package reports with a stage that has `bug`.
fn checked_with(bug: Bug) -> String {
    let _one = locked(&RUNNING);
    // Refused after the first test, whose runner this one shares.
    let _ = selfhost::install(Arc::new(Buggy), Hash128(1), &[]);
    *locked(&BUG) = bug;
    let mut sources = MemorySources::default();
    sources.insert("main.hd", "");
    let store = hd_cache::MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
    assert!(out.diags.has_errors(), "{}", out.render());
    out.render()
}

#[test]
fn a_stage_that_gives_nothing_for_a_file_names_the_file() {
    let report = checked_with(Bug::GivesNothing);
    let why = "the front stage failed on main.hd: it gave nothing";
    assert!(report.contains(why), "{report}");
}

#[test]
fn a_stage_that_stops_says_why() {
    let report = checked_with(Bug::Stops);
    let why = "the front stage failed on main.hd: no job for me";
    assert!(report.contains(why), "{report}");
}

/// That unit may wait for this one, so the run ends here.
#[test]
fn an_interface_that_names_a_unit_it_does_not_reach_names_both() {
    let report = checked_with(Bug::OutOfOrder);
    let why = "its interface names an item of unit std.http, which it does not use";
    assert!(report.contains(why), "{report}");
    assert!(!report.contains("module-cycle"), "{report}");
}
