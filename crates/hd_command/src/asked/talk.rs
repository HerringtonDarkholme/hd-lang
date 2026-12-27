//! A job that asks the program something while it runs: a REPL's session in a
//! build without Wasmtime, whose programs write and read the standard streams
//! of `hd`. What such a job answers starts with a byte: 0 for its end, or 1 for
//! a question, whose answer the program gives with the job `reply`
//! (`selfhost/src/command/session.hd`).

use std::sync::{Mutex, mpsc};

use hd_base::wire::Reader;

use super::lock;

struct Talk {
    said: mpsc::Receiver<Said>,
    replies: mpsc::Sender<Vec<u8>>,
}

/// Whether it is a question, or else the end of the job.
type Said = (bool, Result<Vec<u8>, String>);

/// The job that waits for a reply.
static TALK: Mutex<Option<Talk>> = Mutex::new(None);

/// The other end, for the job's threads, of which one asks at a time.
type Asking = (mpsc::Sender<Said>, mpsc::Receiver<Vec<u8>>);
static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

/// Ends the talk with its job, so that nothing waits for one that panicked.
struct Ends;

impl Drop for Ends {
    fn drop(&mut self) {
        *lock(&ASKING) = None;
    }
}

/// Runs `job` on the fields of a job, `holds`, until it ends or asks.
pub(super) fn talk(
    job: impl FnOnce(Reader<'_>) -> Result<Vec<u8>, String> + Send + 'static,
    holds: &[u8],
) -> Result<Vec<u8>, String> {
    let holds = holds.to_vec();
    let (says, said) = mpsc::channel();
    let (replies, answers) = mpsc::channel();
    *lock(&ASKING) = Some((says.clone(), answers));
    // cost: one thread for each such job.
    std::thread::Builder::new()
        .stack_size(hd_driver::sched::pool::WORKER_STACK)
        .spawn(move || {
            let ends = Ends;
            let answer = job(Reader::new(&holds));
            // Before the program hears of the end, and starts the next talk.
            drop(ends);
            // The program that reads it may have ended.
            let _ = says.send((false, answer));
        })
        .map_err(|e| e.to_string())?;
    listen(Talk { said, replies })
}

/// What the job of `talk` says next.
fn listen(talk: Talk) -> Result<Vec<u8>, String> {
    let said = hd_base::work::uncounted(|| talk.said.recv());
    let (asks, said) = said.map_err(|_| "the compiler failed".to_owned())?;
    if asks {
        *lock(&TALK) = Some(talk);
    }
    let mut out = vec![u8::from(asks)];
    out.extend(said?);
    Ok(out)
}

/// Gives the job that asked `answer`, and runs it on.
pub(super) fn reply(answer: Vec<u8>) -> Result<Vec<u8>, String> {
    let talk = lock(&TALK).take().ok_or("no job of the compiler asked")?;
    (talk.replies.send(answer)).map_err(|_| "the compiler failed".to_owned())?;
    listen(talk)
}

/// Asks the program what `holds` says, from a job of [`talk`].
pub(crate) fn ask(holds: Vec<u8>) -> Result<Vec<u8>, String> {
    let gone = || "the program hd ended".to_owned();
    let asking = lock(&ASKING);
    let (says, replied) = asking.as_ref().ok_or_else(gone)?;
    says.send((true, Ok(holds))).map_err(|_| gone())?;
    hd_base::work::uncounted(|| replied.recv()).map_err(|_| gone())
}
