//! What a command keeps of a whole job (#1510): the answer, under the key of
//! all that the job is a function of ([`crate::disk::Program::key`]), so a run
//! with the same inputs reads one entry and compiles nothing. The files that
//! its documentation includes are known only once it has run, so the answer
//! holds them, and each run looks at them again ([`Trace`]).

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::ResultKey;

use crate::disk::Program;
use crate::doc_include::Trace;

/// The entry of an answer; [`ResultKey::entry`] gives other names to what
/// else is kept under a key.
const ANSWER: Hash128 = Hash128(0);

/// What an answer holds. A program has its own kind of entry, so that the
/// cache removes the one that an edit replaces (#3396).
#[derive(Clone, Copy)]
pub(crate) enum Holds {
    Report,
    Program,
}

/// The answer kept under `key` for `program`.
pub(crate) fn read(
    program: &Program,
    key: Option<ResultKey>,
    holds: Holds,
    store: &dyn CacheStore,
) -> Option<Vec<u8>> {
    let bytes = match holds {
        Holds::Report => key?.read(store, ANSWER),
        Holds::Program => key?.read_program(store, ANSWER),
    }?;
    let mut r = Reader::new(&bytes);
    let trace = Trace::read(&mut r);
    let answer = r.blob();
    (r.ok() && r.at_end() && trace.holds(program)).then(|| answer.to_vec())
}

/// Keeps `answer` under `key`, with the files `trace` that it was made of
/// beside `program`. Nothing is kept when an included file could not be read
/// or when a file changed while the job ran.
pub(crate) fn write(
    program: &Program,
    key: Option<ResultKey>,
    holds: Holds,
    store: &dyn CacheStore,
    trace: Option<&Trace>,
    answer: &[u8],
) {
    let (Some(key), Some(trace)) = (key, trace) else {
        return;
    };
    if program.changed() {
        return;
    }
    let mut w = Writer::default();
    trace.write(&mut w);
    w.blob(answer);
    match holds {
        Holds::Report => key.write(store, ANSWER, &w.bytes),
        Holds::Program => key.write_program(store, ANSWER, &w.bytes),
    }
}
