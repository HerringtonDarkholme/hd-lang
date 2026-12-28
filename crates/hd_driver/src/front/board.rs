//! The threads of a run's front half, and what they give one another: the jobs
//! that hd's loop hands out (`selfhost/src/graph/job.hd`) and their answers, as
//! bytes. The loop decides which worker does which job. A worker has an
//! instance of the front stage of its own, and does one job after another.
//!
//! Cost: one lock and one wakeup for each job and each answer.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::work::Counter;
use hd_base::{NotImplemented, Stage};

use crate::{Run, UnitJob, lock, u32_of};

/// A job for a worker: its number, and the bytes that say its name and its
/// line.
type Mail = (u32, Vec<u8>);

#[derive(Default)]
struct Boxes {
    /// Per worker, the job that it does next.
    jobs: BTreeMap<usize, Mail>,
    ended: Vec<Mail>,
    /// The loop ended: there are no more jobs.
    closed: bool,
    /// The run stops here.
    stopped: bool,
    /// What a worker panicked with.
    panic: Option<Box<dyn Any + Send>>,
}

pub(crate) struct Board {
    boxes: Mutex<Boxes>,
    /// Per worker, told of its next job.
    mail: Vec<Condvar>,
    /// Told when a job ended, or the run stops.
    ended: Condvar,
}

impl Board {
    fn new(workers: usize) -> Self {
        Self {
            boxes: Mutex::default(),
            mail: (0..workers).map(|_| Condvar::new()).collect(),
            ended: Condvar::new(),
        }
    }

    fn send(&self, worker: usize, job: Mail) {
        lock(&self.boxes).jobs.insert(worker, job);
        self.mail[worker].notify_one();
    }

    /// The next job of `worker`; `None` when there will be none.
    fn next(&self, worker: usize) -> Option<Mail> {
        let mut boxes = lock(&self.boxes);
        loop {
            if boxes.closed || boxes.stopped {
                return None;
            }
            if let Some(job) = boxes.jobs.remove(&worker) {
                return Some(job);
            }
            boxes = self.mail[worker]
                .wait(boxes)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The jobs that ended since the last call, once there is one: per job its
    /// number and its answer. Empty when the run stops.
    fn wait(&self) -> Vec<u8> {
        let waits = |boxes: &mut Boxes| boxes.ended.is_empty() && !boxes.stopped;
        let mut boxes = self
            .ended
            .wait_while(lock(&self.boxes), waits)
            .unwrap_or_else(PoisonError::into_inner);
        let mut w = Writer::default();
        if !boxes.stopped {
            for (k, answer) in std::mem::take(&mut boxes.ended) {
                w.u32(k);
                w.blob(&answer);
            }
        }
        w.bytes
    }

    /// Gives the loop what a job answered, or ends the run.
    fn answer(&self, k: u32, answer: Option<Vec<u8>>) {
        let mut boxes = lock(&self.boxes);
        match answer {
            Some(answer) => boxes.ended.push((k, answer)),
            None => boxes.stopped = true,
        }
        self.ended.notify_one();
    }

    /// Lets every worker go.
    fn close(&self) {
        lock(&self.boxes).closed = true;
        self.mail.iter().for_each(Condvar::notify_one);
    }
}

/// Which order the jobs start in, as the loop reads it.
fn order(executor: crate::Executor) -> (u8, u64) {
    use crate::sched::SerialOrder;
    match executor {
        crate::Executor::Serial(SerialOrder::Fifo) => (0, 0),
        crate::Executor::Serial(SerialOrder::Shuffled(seed)) => (2, seed),
        _ => (1, 0),
    }
}

/// What a job called `name` is counted as, and the stage that it is of, for the
/// report of its failure.
fn kind_of(name: &str) -> (&'static str, Stage) {
    match name.split(' ').next() {
        Some("Parse") => ("Parse", Stage::Parse),
        Some("UnitIface") => ("UnitIface", Stage::UnitIface),
        Some("HeaderCheck") => ("HeaderCheck", Stage::HeaderCheck),
        Some("ModulePrep") => ("ModulePrep", Stage::Body),
        Some("Together") => ("Together", Stage::PackageResult),
        _ => ("UnitGraph", Stage::UnitGraph),
    }
}

fn failed(name: &str, why: &str) -> NotImplemented {
    let what = format!("the front stage failed on the job `{name}`: {why}");
    NotImplemented::bug(kind_of(name).1, what)
}

impl Run<'_> {
    /// The front half of the run, on `threads` threads beside this one, which
    /// has the loop and waits, or on this one alone.
    #[inline(never)]
    pub(crate) fn front_half(&self, threads: usize) {
        // The earlier inputs of a REPL session get no job, so that a build does
        // not grow with the session.
        self.kept.get_or_init(|| {
            (0..self.table.units.len())
                .map(|fi| self.read_kept(fi))
                .collect()
        });
        #[cfg(feature = "threads")]
        if threads > 1 {
            let board = &Board::new(threads);
            std::thread::scope(|scope| {
                let started = (0..threads)
                    .map_while(|worker| {
                        std::thread::Builder::new()
                            .name(format!("hd-front-{worker}"))
                            .stack_size(crate::sched::pool::WORKER_STACK)
                            .spawn_scoped(scope, move || self.works(board, worker))
                            .ok()
                    })
                    .count();
                self.run_loop(board, started);
                board.close();
            });
            if let Some(own) = &self.looping.own {
                own.end();
            }
            let panic = lock(&board.boxes).panic.take();
            if let Some(panic) = panic {
                std::panic::resume_unwind(panic);
            }
            return;
        }
        let _ = threads;
        self.run_loop(&Board::new(0), 0);
    }

    /// Does the jobs of `worker` until there are no more.
    fn works(&self, board: &Board, worker: usize) {
        let jobs = std::panic::AssertUnwindSafe(|| {
            let mut instance = None;
            while let Some((k, told)) = board.next(worker) {
                if instance.is_none() {
                    instance = self.stage(Stage::UnitGraph, self.files.stages.hold());
                }
                let answer = (instance.as_mut())
                    .and_then(|instance| hd_cache::task(|| self.does(instance, &told)));
                board.answer(k, answer);
            }
        });
        if let Err(panic) = std::panic::catch_unwind(jobs) {
            lock(&board.boxes).panic.get_or_insert(panic);
            board.answer(0, None);
        }
    }

    /// Does the job that `told` holds in `instance`; `None` when the run stops.
    fn does(&self, instance: &mut crate::selfhost::Held<'_>, told: &[u8]) -> Option<Vec<u8>> {
        let (mut job, line) = self.begin(told);
        let name = job.name.clone();
        let ran = instance.does(
            line,
            &mut |asked| self.unit_answer(&mut job, asked),
            |why| failed(&name, why),
        );
        let answer = self.stage(kind_of(&name).1, ran);
        (self.end(job) && answer.is_some())
            .then_some(answer)
            .flatten()
    }

    /// Starts the job that `told` holds, and gives its line.
    fn begin<'s>(&'s self, told: &[u8]) -> (UnitJob<'s>, Vec<u8>) {
        let text = String::from_utf8_lossy(told);
        let (name, line) = text.split_once('\n').unwrap_or((&text, ""));
        let words: Vec<&str> = line.split(' ').collect();
        if let ["check", m, key, ..] = words[..] {
            let key = u128::from_str_radix(key, 16).map_or_default(hd_base::Hash128);
            if let Some(m) = m.parse().ok().filter(|m| *m < self.check.len()) {
                self.key_of(m, key);
            }
        } else if words[0] == "iface" {
            hd_base::work::add(Counter::StageIfaces, 1);
        } else if words[0] == "order" {
            self.computed(Stage::InitOrder);
        } else if words[0] == "apart" {
            self.computed(Stage::Coherence);
        }
        let name = name.to_owned();
        let job = UnitJob {
            // A module's or unit's job is named by its path.
            _span: Some(hd_base::trace::span("task", || name.clone())),
            started: self.host.clock.now_ns(),
            name,
            ..UnitJob::default()
        };
        (job, line.as_bytes().to_vec())
    }

    /// Ends `job`: whether the run goes on. The loop hears nothing of a failed
    /// input, so the run stores no row of it, and its claims end when it drops.
    fn end(&self, mut job: UnitJob<'_>) -> bool {
        if let Some(bug) = job.failed.take() {
            self.stage::<()>(bug.stage, Err(bug));
            return false;
        }
        if self.stop_source_error() {
            return false;
        }
        self.count_task(kind_of(&job.name).0, job.started);
        true
    }

    pub(crate) fn count_task(&self, kind: &'static str, started: u64) {
        let took = self.host.clock.now_ns().saturating_sub(started);
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind).or_default() += 1;
        *c.stage_ns.entry(kind).or_default() += took;
    }

    /// Runs the loop, which has `workers` workers do the jobs, or does them
    /// itself. It is in the instance that the run opened in: of its own, when
    /// there are workers, so that no long job is ever in its way.
    fn run_loop(&self, board: &Board, workers: usize) {
        let _span = hd_base::trace::span("phase", || "graph".to_owned());
        let stages = self.looping.own.as_ref().unwrap_or(&self.files.stages);
        let mut instance = match stages.hold() {
            Ok(instance) => instance,
            Err(e) => {
                self.stage::<()>(Stage::UnitGraph, Err(e));
                return;
            }
        };
        // The job that the loop does itself now.
        let own = RefCell::new(None::<UnitJob<'_>>);
        let mut rest = UnitJob::default();
        let mut serve = |asked: &[u8]| {
            let end = asked.iter().position(|b| *b == b'\n');
            let (line, told) = asked.split_at(end.unwrap_or(asked.len()));
            let told = told.get(1..).unwrap_or_default();
            let line = String::from_utf8_lossy(line);
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                ["project"] if !told.is_empty() => {
                    let _ = self.project.set(told.to_vec());
                }
                ["workers"] => {
                    let (order, seed) = order(self.host.executor);
                    let mut w = Writer::default();
                    w.u32(u32_of(workers));
                    w.u8(order);
                    w.u64(seed);
                    return w.bytes;
                }
                ["do"] => {
                    if self.follow(Reader::new(told)).is_none() {
                        let what = "the loop's list of what to do does not read";
                        let bug = NotImplemented::bug(Stage::UnitGraph, what.to_owned());
                        self.stage::<()>(Stage::UnitGraph, Err(bug));
                    }
                }
                ["start", worker, k] => match (worker.parse(), k.parse()) {
                    (Ok(worker), Ok(k)) if workers > 0 => board.send(worker, (k, told.to_vec())),
                    _ => *own.borrow_mut() = Some(self.begin(told).0),
                },
                ["end", _] => {
                    hd_base::work::add(Counter::StageJobs, 1);
                    let goes_on = own.borrow_mut().take().is_some_and(|job| self.end(job));
                    return if goes_on { vec![1] } else { Vec::new() };
                }
                ["wait"] => return board.wait(),
                ["record", set, key] => {
                    let key = u128::from_str_radix(key, 16).map_or_default(hd_base::Hash128);
                    return (set.parse())
                        .map_or_default(|set| self.rows.index(set, self.toolchain, key));
                }
                ["text", m] => {
                    return (m.parse().ok())
                        .and_then(|m: usize| {
                            (m < self.texts.len()).then(|| self.texts[m].as_bytes())
                        })
                        .map_or_default(<[u8]>::to_vec);
                }
                _ => {
                    let mut own = own.borrow_mut();
                    return self.unit_answer(own.as_mut().unwrap_or(&mut rest), asked);
                }
            }
            Vec::new()
        };
        let ran = instance.does(self.about(), &mut serve, |why| {
            let own = own.borrow();
            failed(own.as_ref().map_or("graph", |job| &job.name), why)
        });
        self.stage(Stage::UnitGraph, ran);
    }
}
