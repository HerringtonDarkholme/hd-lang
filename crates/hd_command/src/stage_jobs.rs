//! A program of a tool, such as the formatter, that takes jobs.

use hd_driver::selfhost::{Front, Given, UnitColumns};

/// One instance of a program, started by the first job that needs it and
/// kept for the jobs after it. One that fails is dropped, so a job that
/// breaks it never stops the next one.
pub(crate) struct Jobs {
    /// What the errors call the program.
    name: &'static str,
    start: fn() -> Result<Box<dyn Front>, String>,
    running: Option<Box<dyn Front>>,
}

impl Jobs {
    pub(crate) const fn new(
        name: &'static str,
        start: fn() -> Result<Box<dyn Front>, String>,
    ) -> Jobs {
        Jobs {
            name,
            start,
            running: None,
        }
    }

    /// What the program gives for `job`, which is not empty: an empty job
    /// ends an instance.
    ///
    /// cost: the job's own work, and one copy of it in and of its answer
    /// out; the first job loads the program's image.
    pub(crate) fn run(&mut self, job: Vec<u8>) -> Result<UnitColumns, String> {
        self.serve(job, &mut |_| Vec::new())
    }

    /// [`Self::run`] of a job that asks: `answer` answers each request, on
    /// this thread, while the job runs.
    pub(crate) fn serve(
        &mut self,
        job: Vec<u8>,
        answer: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        let mut running = match self.running.take() {
            Some(running) => running,
            None => (self.start)()?,
        };
        let given = running
            .run(
                job,
                Given::Unit(Box::default()),
                &mut hd_driver::selfhost::words(answer),
            )
            .map_err(|why| self.failed(&why))?;
        self.running = Some(running);
        match given {
            Given::Unit(columns) => Ok(*columns),
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => Err(self.failed("it gave a file's columns")),
        }
    }

    /// The error of a program that did not do its job.
    pub(crate) fn failed(&self, why: &str) -> String {
        format!("the {} failed: {why}", self.name)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hd_driver::selfhost::{Front, Given};

    use super::Jobs;

    static STARTS: AtomicUsize = AtomicUsize::new(0);

    /// Gives each job back; the job `trap` ends it, as a trap does.
    struct Echo {
        ended: bool,
    }

    impl Front for Echo {
        fn run(
            &mut self,
            job: Vec<u8>,
            mut given: Given,
            _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<Given, String> {
            self.ended |= job == b"trap";
            if self.ended {
                return Err("it ended".to_owned());
            }
            if let Given::Unit(columns) = &mut given {
                columns[0] = Some(job);
            }
            Ok(given)
        }
    }

    #[test]
    fn a_job_after_one_that_ends_the_program_starts_another() {
        let mut jobs = Jobs::new("echo", || {
            STARTS.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(Echo { ended: false }))
        });
        let mut run = |job: &str| jobs.run(job.into()).map(|[first, ..]| first);
        assert_eq!(run("trap"), Err("the echo failed: it ended".to_owned()));
        assert_eq!(run("a"), Ok(Some(b"a".to_vec())));
        assert_eq!(run("b"), Ok(Some(b"b".to_vec())));
        assert_eq!(STARTS.load(Ordering::Relaxed), 2);
    }
}
