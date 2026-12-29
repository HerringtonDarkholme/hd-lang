//! Collecting a program again after an edit (#3384). A collection is a function
//! of its job and of the answers to its questions (`collect_stage.rs`). So a
//! build keeps the questions of the last collection of each program with a hash
//! of each answer, and what it gave; the next build asks them again, in their
//! order, and takes the program where every answer is the same. An edit that
//! leaves what its function asks for leaves the program: another constant,
//! operator or text, or code that only moved in its file.
//!
//! The precedent is rustc's red-green algorithm (`try_mark_green`), which
//! compares the reads of a stored result in the order it made them. The order
//! matters: a question may only make sense while the answers before it are the
//! same, as one about an instance of a function that is gone.
//!
//! What an answer holds that the program does not depend on is not compared: what
//! it read of the program, as nothing here is stored under that, and the syntax
//! nodes of what a body asks for. The latter are in the program as the origins of
//! its instances, which only the report of a link's limit names, and that report
//! collects them again ([`Env::collect_places`]).
//!
//! Cost: the answers without the stage's own work, which is most of a
//! collection's, and an entry of the questions and the program for each program,
//! which the next collection that differs replaces. The stored bodies are read on
//! all threads first ([`Env::probe_round`]).

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, StableHasher, hash128};
use hd_cache::EntryKind;

use super::collect_stage::{Given, Noted};
use super::collected::Collected;
use super::opt_answers::Question;
use super::starts::Starts;
use super::{Env, Goal, Run, lock};
use crate::tables::Told;

/// The questions of a collection, each with a hash of what its answer was.
#[derive(Default)]
pub(super) struct Log {
    steps: Writer,
}

impl Log {
    /// Adds question `question`, whose answer `answer` was as `noted` says;
    /// whether another build can compare it.
    pub(super) fn note(
        &mut self,
        kind: &str,
        question: &[u8],
        answer: &[u8],
        noted: &Noted,
    ) -> bool {
        let (kind, question, hash) = match noted {
            Noted::Later => return true,
            Noted::Unknown => return false,
            Noted::Words => (kind, question, words_hash(kind, answer)),
            Noted::As(hash) => (kind, question, *hash),
            Noted::Instead(asked, hash) => (WRITTEN, &asked[..], *hash),
        };
        self.steps.str(kind);
        self.steps.blob(question);
        self.steps.hash(hash);
        true
    }

    pub(super) fn bytes(self) -> Vec<u8> {
        self.steps.bytes
    }
}

/// The question for the owned form of a body that the stage wrote.
const WRITTEN: &str = "c_written";

/// The hash of `answer` without what it read of the program, which comes first
/// in all but the row of a type.
fn words_hash(kind: &str, answer: &[u8]) -> Hash128 {
    let mut r = Reader::new(answer);
    if kind != "deep_take" {
        r.blob();
    }
    hash128(r.rest())
}

impl Run<'_> {
    /// Whether the next build may collect this program: an input of a session
    /// has no next one, and std's own build and a fixture share nothing.
    pub(super) fn keeps_collections(&self) -> bool {
        self.session.is_none()
            && !matches!(self.goal, Goal::Fixture { .. })
            && self.package != "std"
    }
}

impl Env<'_> {
    /// Where the collection that `job` asks for is kept, for each program.
    pub(super) fn collection_key(&self, job: &[u8]) -> Hash128 {
        let mut h = StableHasher::new("collected-program-v1");
        self.run.hash_run_settings(&mut h);
        // Whether instances share their copies changes no result.
        h.bytes(&self.opt_settings(false));
        h.str(&self.run.package);
        h.str(&format!("{:?}", self.run.goal));
        h.bytes(job);
        h.finish()
    }

    /// The program that an earlier build kept at `key`, where all that its
    /// collection asked still has the answer it had.
    pub(super) fn recollect(&self, key: Hash128, starts: &Starts) -> Option<Collected> {
        #[cfg(feature = "testing")]
        if super::own::test_hooks::verifies_stored(self.run) {
            return None;
        }
        let sections = self.run.lookup(EntryKind::Collected, key)?;
        let _span = super::phase("collect: again");
        let [nodes, steps, result] = <[_; 3]>::try_from(sections).ok()?;
        self.probe_nodes(&nodes);
        let mut told = Told::default();
        let mut given = Given::again();
        let mut r = Reader::new(&steps);
        while !r.at_end() {
            let (kind, bytes, hash) = (r.str(), r.blob(), r.hash());
            if !r.ok()
                || self.answered(Question { kind, bytes }, &mut told, &mut given) != Some(hash)
            {
                return None;
            }
        }
        let mut program = (self.read_result(&mut Reader::new(&result), &mut told, &given, starts))?
            .ok()?
            .ok()?;
        program.moved = true;
        lock(&self.run.counters).collected_again += 1;
        Some(program)
    }

    /// What `asked` has as its answer in this build, as a [`Log`] hashes it.
    fn answered(&self, asked: Question<'_>, told: &mut Told, given: &mut Given) -> Option<Hash128> {
        let kind = asked.kind;
        let answer = if kind.starts_with("c_") {
            self.collect_answer(asked, told, given)?
        } else {
            self.stated_answer(asked, told)
        };
        match std::mem::take(&mut given.noted) {
            Noted::Words => Some(words_hash(kind, &answer)),
            Noted::As(hash) => Some(hash),
            _ => None,
        }
    }

    /// Reads the stored bodies of `nodes`, all that the collection asked for, and
    /// makes those that no store has, which the compiler generates, on all
    /// threads: one after another they are most of the time. A body that the
    /// store has another form of waits for the question that reaches it.
    fn probe_nodes(&self, nodes: &[u8]) {
        let nodes = &mut Reader::new(nodes);
        let named = self.run.learn_nodes(nodes, &mut Told::default());
        // A release build stores components, which the questions own.
        if self.run.summaries.is_some() {
            return;
        }
        let named = named.unwrap_or_default();
        let (_, unkeyed) = self.probe_batch(&named, 1);
        self.own_together(&unkeyed);
    }

    /// Notes, for `Collect` to fail with, that `kept` is not the program that
    /// was `made` in its place.
    pub(super) fn compare_collections(&self, kept: &Collected, made: &Collected) {
        if kept.file != made.file || kept.inits != made.inits || kept.cuts != made.cuts {
            let what = "the stored program differs from collecting it again: an answer it had is not in its record";
            lock(&self.p.bodies.own_error).get_or_insert_with(|| what.to_owned());
        }
    }
}
