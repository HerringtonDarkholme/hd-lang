//! The workers of a command of the program `hd`: more instances of the
//! program, each on a thread of its own, which `Launcher.send!` names by
//! number.
//!
//! cost: per worker two threads, of which one sleeps until it ends, and one
//! instance on the mapped image; per job, one copy of it and one of its
//! answer each way.

use std::sync::{Arc, mpsc};

use crate::engine::stages::host::HostIo;
use crate::engine::stages::host::native::{Completion, NativeCall, pending};

use super::super::setup;
use super::{Program, run};

/// A job, and the send that waits for its answer.
type Job = (Vec<u8>, Sent);

/// Dropped without an answer, it says that there is none: the worker ended.
struct Sent(Option<Completion<Option<Vec<u8>>>>);

impl Sent {
    fn answer(&mut self, answer: Option<Vec<u8>>) {
        if let Some(sent) = self.0.take() {
            sent.complete(Ok(answer));
        }
    }
}

impl Drop for Sent {
    fn drop(&mut self) {
        self.answer(None);
    }
}

/// The jobs of a worker that runs.
type Link = mpsc::Sender<Job>;

/// The workers of a command, by number.
#[derive(Default)]
pub(super) struct Workers(Vec<Option<Link>>);

/// What an instance of the program is.
pub(super) enum Role {
    /// The command, which sends jobs.
    Command {
        program: Arc<Program>,
        workers: Workers,
    },
    /// A worker, which answers them. It ends when the command drops its end.
    Worker(Jobs),
}

/// A worker's end of its link.
pub(super) struct Jobs {
    jobs: mpsc::Receiver<Job>,
    running: Option<Sent>,
}

impl Role {
    pub(super) fn send(&mut self, member: usize, job: Vec<u8>) -> NativeCall<Option<Vec<u8>>> {
        let Self::Command {
            program,
            workers: Workers(workers),
        } = self
        else {
            return NativeCall::Ready(Ok(None));
        };
        if workers.len() <= member {
            workers.resize_with(member + 1, || None);
        }
        let (call, sent) = pending(|| ());
        let mut job = (job, Sent(Some(sent)));
        // A worker that ended takes no job: the next one starts.
        for _ in 0..2 {
            let link = &mut workers[member];
            if link.is_none() {
                *link = start(program);
            }
            let Some(worker) = link else { break };
            match worker.send(job) {
                Ok(()) => return NativeCall::Pending(call),
                Err(mpsc::SendError(back)) => {
                    job = back;
                    *link = None;
                }
            }
        }
        drop(job);
        NativeCall::Pending(call)
    }

    pub(super) fn next(&mut self, answer: Vec<u8>) -> Option<Vec<u8>> {
        let Self::Worker(Jobs { jobs, running }) = self else {
            return None;
        };
        if let Some(mut sent) = running.take() {
            sent.answer(Some(answer));
        }
        let (job, sent) = jobs.recv().ok()?;
        *running = Some(sent);
        Some(job)
    }
}

fn start(program: &Arc<Program>) -> Option<Link> {
    let (tx, jobs) = mpsc::channel();
    let program = Arc::clone(program);
    let role = Role::Worker(Jobs {
        jobs,
        running: None,
    });
    std::thread::Builder::new()
        .name("hd-worker".into())
        // cost: one thread per worker of a command, at most `cli.jobs`.
        .spawn(move || {
            let host = setup(&program.contract, vec!["--worker".to_owned()]);
            // The command learns that the worker ended, and says so itself.
            let ended = run(&program, &host, HostIo::process(), role, &Arc::default());
            if let Err(error) = ended.and_then(|end| end.report(|text| eprint!("{text}"))) {
                eprintln!("error: {error}");
            }
        })
        .ok()?;
    Some(tx)
}
