//! A job that asks the program `hd` something while it runs: a durable run's
//! engine, and the record of a REPL's session, are functions of the program
//! (`selfhost/src/durable`), and the guest whose calls they record runs here.
//! The program asks for such a job with `serving`, and the answer is the job's,
//! or the next question; it answers that with `stage`, whose own answer is the
//! next of the two (`selfhost/src/command/serving.hd`). So one side waits for
//! the other at every moment, and the program has nothing else to do: its
//! thread waits here, which its other tasks would see.
//!
//! cost: a question is for each recorded call of a durable run two, and for a
//! REPL one at the end of each input. It costs about 2 us where the other side
//! answers within [`LOOKS`], and else a sleep and a wake, 15 us each on a
//! virtual machine, beside the sync of a row of the journal.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hd_base::wire::Reader;
use hd_run::durable::{Probe, Stage};

use crate::lock;

/// What the program gets, and [`ANSWERED`] and its siblings what it gives
/// (`selfhost/src/command/serving.hd`).
const ENDED: u8 = 0;
const ASKED: u8 = 1;
const PROBED: u8 = 2;
const PROBE_FAILED: u8 = 3;

const ANSWERED: u8 = 0;
const FAILED: u8 = 1;
const PROBES: u8 = 2;

/// How long a side looks for what the other says before it sleeps: about what
/// its sleep and its wake cost, so looking in vain costs no more than twice the
/// better choice (Karlin et al., "Competitive randomized algorithms for
/// nonuniform problems", 1990), as an adaptive lock does.
const LOOKS: Duration = Duration::from_micros(50);

/// Whether the other side can run while this one looks.
fn beside() -> bool {
    static BESIDE: OnceLock<bool> = OnceLock::new();
    *BESIDE.get_or_init(|| std::thread::available_parallelism().is_ok_and(|n| n.get() > 1))
}

/// The two ends of what one side tells the other.
struct Line<T>(Mutex<Sender<T>>, Mutex<Receiver<T>>);

impl<T> Default for Line<T> {
    fn default() -> Self {
        let (said, hears) = channel();
        Self(Mutex::new(said), Mutex::new(hears))
    }
}

impl<T> Line<T> {
    fn say(&self, what: T) {
        // ruled out: this has the other end too.
        let _ = lock(&self.0).send(what);
    }

    fn hear(&self) -> Option<T> {
        hear(&lock(&self.1))
    }
}

/// What `hears` gets, looking for it before this thread sleeps.
pub(crate) fn hear<T>(hears: &Receiver<T>) -> Option<T> {
    look(|| match hears.try_recv() {
        Ok(what) => Some(Some(what)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(None),
    })
    .unwrap_or_else(|| hears.recv().ok())
}

/// What `there` finds within [`LOOKS`].
pub(crate) fn look<T>(there: impl Fn() -> Option<T>) -> Option<T> {
    let asked = Instant::now();
    while beside() && asked.elapsed() < LOOKS {
        let found = there();
        if found.is_some() {
            return found;
        }
        std::hint::spin_loop();
    }
    None
}

/// The one talk that a program has at a time.
#[derive(Default)]
pub(crate) struct Talk {
    /// Whether a job runs that the program waits for.
    serves: AtomicBool,
    to_program: Line<Result<Vec<u8>, String>>,
    to_guest: Line<Vec<u8>>,
}

/// Ends the talk of a job, with its answer if it did not panic.
struct Ends {
    talk: Arc<Talk>,
    answer: Option<Result<Vec<u8>, String>>,
}

impl Drop for Ends {
    fn drop(&mut self) {
        let answer = self.answer.take();
        let answer = answer.unwrap_or_else(|| Err("the program's host failed".to_owned()));
        self.talk.serves.store(false, Ordering::Release);
        self.talk
            .to_program
            .say(answer.map(|answer| [&[ENDED][..], &answer].concat()));
    }
}

impl Talk {
    /// Runs `job`, which may ask the program through [`Talk::stage`], on a
    /// thread of its own, and gives its first question, or its answer.
    pub(crate) fn serve(
        self: &Arc<Self>,
        job: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    ) -> Result<Vec<u8>, String> {
        self.serves.store(true, Ordering::Release);
        let ends = Ends {
            talk: Arc::clone(self),
            answer: None,
        };
        // cost: one thread for each durable run, and each input of a REPL.
        let thread = std::thread::Builder::new().stack_size(crate::WORKER_STACK);
        // Where no thread starts, `ends` goes with its closure, and says so.
        let _ = thread.spawn(move || {
            let mut ends = ends;
            ends.answer = Some(job());
        });
        self.next()
    }

    /// Takes what the program says to the last question, and gives the next.
    pub(crate) fn told(&self, said: Vec<u8>) -> Result<Vec<u8>, String> {
        if !self.serves.load(Ordering::Acquire) {
            return Err("there is no question to answer".to_owned());
        }
        self.to_guest.say(said);
        self.next()
    }

    fn next(&self) -> Result<Vec<u8>, String> {
        self.to_program
            .hear()
            .unwrap_or_else(|| Err("the program's host ended".to_owned()))
    }

    /// What answers a guest's engine, or its record, by asking the program.
    pub(crate) fn stage(self: &Arc<Self>) -> Talking {
        Talking(Arc::clone(self))
    }

    fn ask(&self, kind: u8, what: &[u8]) -> io::Result<Vec<u8>> {
        if !self.serves.load(Ordering::Acquire) {
            return Err(io::Error::other(
                "internal: the program `hd` does not wait for this",
            ));
        }
        self.to_program.say(Ok([&[kind][..], what].concat()));
        self.to_guest
            .hear()
            .ok_or_else(|| io::Error::other("the program `hd` ended"))
    }
}

/// See [`Talk::stage`].
pub(crate) struct Talking(Arc<Talk>);

impl Stage for Talking {
    fn ask(&mut self, job: Vec<u8>, probe: &mut dyn Probe) -> io::Result<Vec<u8>> {
        let mut said = self.0.ask(ASKED, &job)?;
        loop {
            match said.first() {
                Some(&ANSWERED) => {
                    said.remove(0);
                    return Ok(said);
                }
                Some(&FAILED) => {
                    return Err(io::Error::other(
                        String::from_utf8_lossy(&said[1..]).into_owned(),
                    ));
                }
                Some(&PROBES) => {
                    let mut r = Reader::new(&said[1..]);
                    let (module, name) = (r.str(), r.str());
                    said = match probe.probe(module, name, r.rest()) {
                        Ok(found) => self.0.ask(PROBED, &found)?,
                        Err(why) => self.0.ask(PROBE_FAILED, why.to_string().as_bytes())?,
                    };
                }
                _ => return Err(hd_run::durable::unreadable()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hd_base::wire::Writer;
    use hd_run::durable::NoHost;

    use super::*;

    /// A probe that says what it was asked.
    struct Echo;

    impl Probe for Echo {
        fn probe(&mut self, module: &str, name: &str, args: &[u8]) -> io::Result<Vec<u8>> {
            if args.is_empty() {
                return Err(io::Error::other(format!("{module} has no {name}")));
            }
            Ok([module.as_bytes(), name.as_bytes(), args].concat())
        }
    }

    /// The program's side: each answer of `said`, and what each got.
    fn program(
        talk: &Arc<Talk>,
        job: impl FnOnce(Talking) -> Result<Vec<u8>, String> + Send + 'static,
        said: Vec<Vec<u8>>,
    ) -> Vec<Result<Vec<u8>, String>> {
        let stage = talk.stage();
        let mut heard = vec![talk.serve(move || job(stage))];
        heard.extend(said.into_iter().map(|said| talk.told(said)));
        heard
    }

    fn probes(module: &str, name: &str, args: &[u8]) -> Vec<u8> {
        let mut w = Writer {
            bytes: vec![PROBES],
        };
        w.str(module);
        w.str(name);
        w.bytes.extend_from_slice(args);
        w.bytes
    }

    #[test]
    fn a_job_asks_the_program_and_then_ends() {
        let talk = Arc::new(Talk::default());
        let asks = |mut stage: Talking| {
            let first = stage.ask(b"one".to_vec(), &mut Echo).unwrap();
            let second = stage.ask(b"two".to_vec(), &mut NoHost).unwrap_err();
            Ok([first, second.to_string().into_bytes()].concat())
        };
        let heard = program(
            &talk,
            asks,
            vec![
                probes("fs", "stat", b"!"),
                probes("fs", "gone", b""),
                [&[ANSWERED][..], b"first "].concat(),
                [&[FAILED][..], b"refused"].concat(),
            ],
        );
        let told: Vec<&[u8]> = vec![
            b"\x01one",
            b"\x02fsstat!",
            b"\x03fs has no gone",
            b"\x01two",
            b"\x00first refused",
        ];
        assert_eq!(
            heard,
            told.into_iter().map(|t| Ok(t.to_vec())).collect::<Vec<_>>()
        );
        // The next job of the same program.
        let next = program(&talk, |_| Err("no".to_owned()), Vec::new());
        assert_eq!(next, [Err("no".to_owned())]);
    }

    #[test]
    fn a_question_outside_of_a_served_job_and_a_panic_fail() {
        let talk = Arc::new(Talk::default());
        let asked = talk.stage().ask(vec![1], &mut NoHost).unwrap_err();
        assert!(asked.to_string().contains("does not wait"), "{asked}");
        let heard = program(&talk, |_| panic!("the job's own"), Vec::new());
        assert_eq!(heard, [Err("the program's host failed".to_owned())]);
        assert!(talk.told(vec![ANSWERED]).is_err());
    }
}
