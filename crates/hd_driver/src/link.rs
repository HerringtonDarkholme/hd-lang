//! Thin Rust host for the `code` stage (`selfhost/src/link/program.hd`):
//! runs `Asked::Link`, `Asked::Units`, and `Asked::Part` (`Crew`) on behalf of
//! the back-half coordinator (`selfhost/src/program/coordinator.hd`), serving
//! zero-copy body bytes from `Run::blobs` (no `KeptBody` or `Body::of` copy)
//! and unit bytes from `UnitBytes`, and storing the finished module directly
//! into `Run` without copying Wasm back through the coordinator.
//!
//! Cost: one copy of each question/answer crossing `code_stage`, O(1) blob
//! lookup per emitted body, and parallel execution across chunks and units.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::tir::NONE;
use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, NotImplemented, Stage, StageResult};
use hd_cache::EntryKind;

use super::back::op as back_op;
use super::host::blobs::Blob;
use super::host::{DriverHost, JobCtx};
use super::selfhost::{self, Asked, Crew, StageRunner};
use super::unit_bytes::UnitBytes;
use super::{CacheSection, Run, lock};

fn outline_bytes(bytes: &[u8]) -> Option<&[u8]> {
    let word = |b: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            b.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let block_at = 16usize.checked_add(word(bytes, 4)? as usize)?;
    let block = bytes.get(block_at..)?;
    let words = word(block, 12)? as usize;
    let end = block_at
        .checked_add(16)?
        .checked_add(words.checked_mul(4)?)?;
    bytes.get(..end)
}

struct LinkCtx<'a, 'd> {
    run: &'a Run<'a>,
    driver: &'a DriverHost<'d>,
    link_settings: &'a [u8],
}

/// One chunk's link input prepared by the back-half coordinator.
struct ChunkJob<'a> {
    stores: bool,
    job: &'a [u8],
    /// The file that `job` ends with, for each request of the emitter.
    file: &'a [u8],
    /// Each distinct body's `BlobId` in `Run::blobs`.
    bodies: Vec<u32>,
    body_read: Vec<AtomicBool>,
    /// Each instance row's body index (`NONE` when bodiless).
    instances: Vec<u32>,
}

/// Outcome of linking one chunk in `code_stage`.
enum ChunkResult {
    Ok {
        wasm: Vec<u8>,
        functions: Vec<crate::wasm::FunctionOrigins>,
        form: Vec<u8>,
        emitted: Vec<u32>,
        decoded: Vec<u32>,
    },
    Refused {
        why: u8,
        code: String,
        row: u32,
        words: String,
    },
}

impl Run<'_> {
    /// A stored link `sections` as this run's program or chunks; false when
    /// they do not decode, and the program is linked.
    pub(super) fn linked(&self, sections: &[CacheSection]) -> bool {
        if self.test_chunks.is_none() {
            let Some(w) = sections.first() else {
                return false;
            };
            let _ = self.wasm.set(w.to_vec());
            return true;
        }
        let Some((manifest, wasm)) = sections.split_first() else {
            return false;
        };
        let (counts, rest) = manifest.as_chunks::<4>();
        if !rest.is_empty() || (counts.is_empty() && wasm.len() != 1) {
            return false;
        }
        if counts.is_empty() {
            let _ = self.wasm.set(wasm[0].to_vec());
            return true;
        }
        if counts.len() != wasm.len() {
            return false;
        }
        let _ = self
            .chunk_cases
            .set(counts.iter().map(|c| u32::from_le_bytes(*c)).collect());
        let _ = self
            .chunk_wasm
            .set(wasm.iter().map(|w| w.to_vec()).collect());
        true
    }
}

/// Runs `code_stage` for all link chunks requested by `Coordinator`
/// (`EXT_LINK_PROGRAMS`), keeping finished Wasm and origins directly in
/// `Run` so megabytes of Wasm never copy back into the coordinator.
pub(super) fn link_programs<'a>(
    run: &'a Run<'a>,
    driver: &'a DriverHost<'_>,
    link_settings: &'a [u8],
    bytes: &[u8],
) -> Option<Vec<u8>> {
    LinkCtx {
        run,
        driver,
        link_settings,
    }
    .link_programs(bytes)
}

impl LinkCtx<'_, '_> {
    fn link_programs(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut r = Reader::new(bytes);
        let stored_link = r.u8() != 0;
        let prog_key = r.hash();
        let is_split_tests = r.u8() != 0;
        let chunk_cases: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        let count = r.count();
        let mut chunks = Vec::with_capacity(count);
        for _ in 0..count {
            let stores = r.u8() != 0;
            let file_at = r.u32() as usize;
            let job = r.blob();
            let file = job.get(file_at..)?;
            let b_count = r.count();
            let bodies: Vec<u32> = (0..b_count).map(|_| r.u32()).collect();
            let body_read = (0..b_count).map(|_| AtomicBool::new(false)).collect();
            let i_count = r.count();
            let instances: Vec<u32> = (0..i_count).map(|_| r.u32()).collect();
            chunks.push(ChunkJob {
                stores,
                job,
                file,
                bodies,
                body_read,
                instances,
            });
        }
        if !r.ok() || !r.at_end() {
            return None;
        }
        // Release worker `opt` instances before `code_stage` runs.
        self.driver.keep.end_stages();
        let built = self.run.part("Link", || {
            if chunks.len() == 1 {
                vec![self.link_one(&chunks[0])]
            } else {
                crate::sched::par_map(&chunks, |chunk| self.link_one(chunk))
            }
        })?;
        let mut wasms = Vec::with_capacity(built.len());
        let mut session_form = Vec::new();
        let mut chunk_events = Vec::with_capacity(built.len());
        for (idx, res) in built.into_iter().enumerate() {
            match res {
                ChunkResult::Ok {
                    wasm,
                    functions,
                    form,
                    emitted,
                    decoded,
                } => {
                    if self.run.map_instructions && idx == 0 {
                        let _ = self.run.instruction_origins.set(functions);
                    }
                    if idx == 0 {
                        session_form = form;
                    }
                    wasms.push(wasm);
                    chunk_events.push((emitted, decoded));
                }
                ChunkResult::Refused {
                    why,
                    code,
                    row,
                    words,
                } => {
                    let mut w = Writer::default();
                    w.u8(0);
                    w.u32(crate::tir::u32_of(idx));
                    w.u8(why);
                    w.str(&code);
                    w.u32(row);
                    w.str(&words);
                    return Some(w.bytes);
                }
            }
        }
        if !chunk_cases.is_empty() {
            let manifest: Vec<u8> = chunk_cases.iter().flat_map(|n| n.to_le_bytes()).collect();
            let mut sections: Vec<&[u8]> = vec![&manifest];
            sections.extend(wasms.iter().map(Vec::as_slice));
            if stored_link {
                self.run.put(EntryKind::Link, prog_key, &sections);
            }
            let _ = self.run.chunk_cases.set(chunk_cases);
            let _ = self.run.chunk_wasm.set(wasms);
        } else if let Some(wasm) = wasms.into_iter().next() {
            if stored_link {
                let sections: &[&[u8]] = if is_split_tests {
                    &[&[], &wasm]
                } else {
                    &[&wasm]
                };
                self.run.put(EntryKind::Link, prog_key, sections);
            }
            let _ = self.run.wasm.set(wasm);
        }
        let mut w = Writer::default();
        w.u8(1);
        w.blob(&session_form);
        w.len_of(&chunk_events);
        for (emitted, decoded) in chunk_events {
            w.len_of(&emitted);
            for row in emitted {
                w.u32(row);
            }
            w.len_of(&decoded);
            for bidx in decoded {
                w.u32(bidx);
            }
        }
        Some(w.bytes)
    }

    fn link_one(&self, chunk: &ChunkJob<'_>) -> ChunkResult {
        let threads = crate::sched::map_width();
        // Two workers a thread, so that a slow core leaves no thread idle for
        // long. Alone, the instance that links does all the work itself.
        let workers = if threads == 1 { 1 } else { 2 * threads };
        let runner = match selfhost::code() {
            Ok(r) => r,
            Err(why) => return linker_err(&why),
        };
        let mut serves = Serves {
            env: self,
            chunk,
            runner,
            asks: Talk {
                env: self,
                chunk,
                job: JobCtx::default(),
            },
            inner: None,
            kept: UnitBytes::default(),
            crew: Crew::new(runner, workers),
            failed: None,
        };
        let mut stage = match runner.code() {
            Ok(s) => s,
            Err(why) => return linker_err(&why),
        };
        let span = hd_base::trace::span("phase", || "link: program".to_owned());
        let answer = selfhost::answer(&mut *stage, Asked::Link, chunk.job.to_vec(), &mut |q| {
            serves.answer(q)
        });
        drop(span);
        if let Some(failed) = serves.failed {
            return ChunkResult::Refused {
                why: back_op::WHY_LINKER,
                code: String::new(),
                row: NONE,
                words: failed.what,
            };
        }
        if let Some((_, err)) = lock(&self.driver.stage_stop).as_ref() {
            return linker_err(&err.what);
        }
        let mut answer = match answer {
            Ok(a) => a,
            Err(why) => return linker_err(&why),
        };
        let mut r = Reader::new(&answer);
        if r.u8() == 0 {
            let why = r.u8();
            let code = r.str().to_owned();
            let row = r.u32();
            let words = r.str().to_owned();
            let words = if why == back_op::WHY_LINKER {
                format!("the `code` stage failed: {words}")
            } else {
                words
            };
            return ChunkResult::Refused {
                why,
                code,
                row,
                words,
            };
        }
        let reused = r.count();
        let emitted: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        let shims = r.count();
        let worked = r.u32() as usize;
        let Some(functions) = crate::wasm::read_origins(&mut r) else {
            return linker_err("a message of another form");
        };
        let form = r.blob().to_vec();
        if !r.ok() {
            return linker_err("a message of another form");
        }
        let at = r.pos();
        self.count_link(chunk, reused, &emitted, shims, worked);
        let decoded: Vec<u32> = chunk
            .body_read
            .iter()
            .enumerate()
            .filter_map(|(i, hit)| hit.load(Ordering::Relaxed).then_some(crate::tir::u32_of(i)))
            .collect();
        ChunkResult::Ok {
            wasm: answer.split_off(at),
            functions,
            form,
            emitted: if chunk.stores { emitted } else { Vec::new() },
            decoded,
        }
    }

    fn count_link(
        &self,
        chunk: &ChunkJob<'_>,
        reused: usize,
        emitted: &[u32],
        shims: usize,
        worked: usize,
    ) {
        use hd_base::work::{Counter, add};
        add(Counter::UnitsReused, reused as u64);
        add(Counter::UnitsEmitted, emitted.len() as u64);
        add(Counter::StageUnits, (emitted.len() + shims) as u64);
        add(Counter::LinkedFunctions, worked as u64);
        let mut c = lock(&self.run.counters);
        c.linked_functions += worked;
        if !chunk.stores {
            return;
        }
        drop(hd_base::trace::span("phase", || {
            format!("link: units emitted {}, reused {reused}", emitted.len())
        }));
        c.units_reused += reused;
        c.shims_emitted += shims;
    }

    fn body_blob(&self, chunk: &ChunkJob<'_>, idx: usize) -> Option<Blob> {
        let &blob_id = chunk.bodies.get(idx)?;
        let blob = self.driver.keep.blobs.get(blob_id).ok()?;
        chunk.body_read[idx].store(true, Ordering::Relaxed);
        Some(blob)
    }

    /// Builds an emitter request (`back_op::LINK_REQUEST_VERSION`) directly from
    /// zero-copy `BlobArena` handles without decoding `Body`.
    fn emitter_request(
        &self,
        chunk: &ChunkJob<'_>,
        bodies: &[u8],
        rest: &[u8],
    ) -> StageResult<Vec<u8>> {
        let nums = bodies.as_chunks::<4>().0;
        let mut held = Writer::default();
        // Deep type rows are pulled on demand via `deep_take`.
        held.u32(0);
        held.len_of(nums);
        for number in nums {
            let idx = u32::from_le_bytes(*number) as usize;
            let blob = self.body_blob(chunk, idx).ok_or_else(another_form)?;
            held.blob(blob.as_bytes());
        }
        lock(&self.run.counters).link_bodies += nums.len();
        let mut w = Writer::default();
        w.u32(back_op::LINK_REQUEST_VERSION);
        w.blob(self.link_settings);
        w.bytes.extend(held.bytes);
        w.bytes.extend_from_slice(rest);
        w.blob(chunk.file);
        Ok(w.bytes)
    }

    /// The entries of the units keyed `keys` (`LH_GET`): all 4 sections
    /// `[insts, types, unit, reads]` verbatim so `pkg.link.units` verifies
    /// red-green reads in-process via `pkg.program.red_green.Verifier`.
    fn unit_entries(&self, keys: &[u8], kept: &mut UnitBytes) -> Vec<u8> {
        let entries = crate::sched::par_map(keys.as_chunks::<16>().0, |key| {
            let key = Hash128(u128::from_le_bytes(*key));
            let sections = self.run.lookup(EntryKind::Unit, key)?;
            (sections.len() == 4).then_some(sections)
        });
        let len = entries
            .iter()
            .flatten()
            .flat_map(|s| s.iter())
            .map(|s| 4 + s.len())
            .sum::<usize>();
        let mut w = Writer::default();
        w.bytes.reserve_exact(entries.len() + len);
        for entry in entries {
            w.u8(u8::from(entry.is_some()));
            for section in entry.into_iter().flatten() {
                w.blob(&section);
                kept.stored(w.bytes.len(), section);
            }
        }
        kept.end(w.bytes.len());
        w.bytes
    }

    /// What the store has under each of `keys` of what an earlier link made of
    /// a unit (`LH_MADE`).
    fn unit_made(&self, keys: &[u8], kept: &mut UnitBytes) -> Vec<u8> {
        let entries = crate::sched::par_map(keys.as_chunks::<16>().0, |key| {
            let key = Hash128(u128::from_le_bytes(*key));
            self.run.lookup(EntryKind::Linked, key)
        });
        let mut w = Writer::default();
        for entry in entries {
            let held = entry.and_then(|sections| sections.into_iter().next());
            w.blob(held.as_deref().unwrap_or_default());
            if let Some(held) = held {
                kept.stored(w.bytes.len(), held);
            }
        }
        kept.end(w.bytes.len());
        w.bytes
    }

    fn unit_keep_made(&self, question: &[u8]) -> Option<()> {
        let mut r = Reader::new(question);
        let mut entries = Vec::new();
        while r.ok() && !r.at_end() {
            entries.push((r.hash(), r.blob()));
        }
        if !r.ok() {
            return None;
        }
        crate::sched::par_map(&entries, |(key, entry)| {
            self.run.put(EntryKind::Linked, *key, &[entry]);
        });
        Some(())
    }

    fn unit_store(&self, question: &[u8], kept: &UnitBytes) -> Option<()> {
        let mut r = Reader::new(question);
        let units: Vec<_> = (0..r.count())
            .map(|_| {
                let (key, insts, types) = (r.hash(), r.blob(), r.blob());
                let (from, len) = (r.u32() as usize, r.u32() as usize);
                let unit = kept.get(from, len)?;
                let reads = r.blob();
                Some((key, [insts, types, unit, reads]))
            })
            .collect::<Option<_>>()?;
        if !r.ok() || !r.at_end() {
            return None;
        }
        crate::sched::par_map(&units, |(key, sections)| {
            self.run.put(EntryKind::Unit, *key, sections);
        });
        Some(())
    }
}

fn linker_err(why: &str) -> ChunkResult {
    ChunkResult::Refused {
        why: back_op::WHY_LINKER,
        code: String::new(),
        row: NONE,
        words: format!("the `code` stage failed: {why}"),
    }
}

fn failed(why: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Link, format!("the `code` stage failed: {why}"))
}

fn another_form() -> NotImplemented {
    failed("a message of another form")
}

/// Answers questions from the `code` stage (linker and emitter).
struct Talk<'l, 'a, 'd> {
    env: &'l LinkCtx<'a, 'd>,
    chunk: &'l ChunkJob<'l>,
    job: JobCtx<'d>,
}

impl Talk<'_, '_, '_> {
    fn answer(&mut self, question: &[u8]) -> Vec<u8> {
        if question.first().is_some_and(|&b| b < b' ') {
            return self
                .env
                .driver
                .serve_or_abort(None, &mut self.job, question);
        }
        if let Some(bytes) = question.strip_prefix(b"e_callees ") {
            return self.e_callees(bytes).unwrap_or_else(|| {
                self.env.driver.record_stop(
                    Stage::Link,
                    NotImplemented::bug(
                        Stage::Link,
                        "the `code` stage sent a malformed `e_callees` request",
                    ),
                );
                Vec::new()
            });
        }
        self.env.driver.record_stop(
            Stage::Link,
            NotImplemented::bug(
                Stage::Link,
                "the `code` stage sent an unreadable host request",
            ),
        );
        Vec::new()
    }

    fn e_callees(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let r = &mut Reader::new(bytes);
        // Empty tables header written by `pkg.emit.request`.
        if r.u32() != 0 || r.u32() != 0 || r.u32() != 0 {
            return None;
        }
        let mut w = Writer::default();
        while !r.at_end() {
            let row = r.u32() as usize;
            let body_idx = self.chunk.instances.get(row).copied().unwrap_or(NONE);
            w.u32(0);
            if body_idx != NONE
                && let Some(blob) = self.env.body_blob(self.chunk, body_idx as usize)
                && let Some(outline) = outline_bytes(blob.as_bytes())
            {
                w.blob(outline);
            } else {
                w.u32(0);
            }
        }
        r.ok().then_some(w.bytes)
    }
}

/// The questions of one link's job, answered (`pkg.link.host`).
struct Serves<'l, 'a, 'd> {
    env: &'l LinkCtx<'a, 'd>,
    chunk: &'l ChunkJob<'l>,
    runner: &'l dyn StageRunner,
    asks: Talk<'l, 'a, 'd>,
    /// Of the emitter that runs in the job's own instance.
    inner: Option<Talk<'l, 'a, 'd>>,
    /// All the units' bytes: the answers to `LH_GET`, `LH_EMIT`, `LH_MADE`,
    /// and what `LH_KEEP` gave, in order.
    kept: UnitBytes,
    crew: Crew<'l>,
    failed: Option<NotImplemented>,
}

impl Serves<'_, '_, '_> {
    fn answer(&mut self, question: &[u8]) -> Vec<u8> {
        let Some((&kind, words)) = question.split_last() else {
            self.failed
                .get_or_insert_with(|| failed("empty link host request"));
            return Vec::new();
        };
        let made = match kind {
            back_op::LH_PARTS => self.crew.run(words, &self.kept).map_err(|why| failed(&why)),
            back_op::LH_GET => {
                let _span = hd_base::trace::span("phase", || "link: stored units".to_owned());
                Ok(self.env.unit_entries(words, &mut self.kept))
            }
            back_op::LH_PUT => {
                let _span = hd_base::trace::span("phase", || "link: store units".to_owned());
                let stored = self.env.unit_store(words, &self.kept);
                stored.map(|()| Vec::new()).ok_or_else(another_form)
            }
            back_op::LH_MADE => {
                let _span = hd_base::trace::span("phase", || "link: earlier passes".to_owned());
                Ok(self.env.unit_made(words, &mut self.kept))
            }
            back_op::LH_KEEP_MADE => {
                let _span = hd_base::trace::span("phase", || "link: store passes".to_owned());
                let stored = self.env.unit_keep_made(words);
                stored.map(|()| Vec::new()).ok_or_else(another_form)
            }
            back_op::LH_EMIT => self.emit(words),
            back_op::LH_REQUEST => self.request(words),
            back_op::LH_KEEP => {
                self.inner = None;
                self.kept.made(words.len(), words.to_vec());
                self.kept.end(words.len());
                Ok(Vec::new())
            }
            back_op::LH_INNER => {
                return self.inner.as_mut().map_or_else(
                    || {
                        self.failed
                            .get_or_insert_with(|| failed("unexpected inner emitter request"));
                        Vec::new()
                    },
                    |talk| talk.answer(words),
                );
            }
            back_op::LH_ASKED => return self.asks.answer(words),
            other => Err(failed(&format!("unknown link host request opcode {other}"))),
        };
        made.unwrap_or_else(|why| {
            self.failed.get_or_insert(why);
            Vec::new()
        })
    }

    /// The answers of as many instances of the stage to the requests that
    /// `words` list, at once.
    fn emit(&mut self, words: &[u8]) -> StageResult<Vec<u8>> {
        let mut r = Reader::new(words);
        let mut asked = Vec::new();
        while r.ok() && !r.at_end() {
            asked.push((r.blob(), r.blob()));
        }
        if !r.ok() {
            return Err(another_form());
        }
        let (env, chunk, runner) = (self.env, self.chunk, self.runner);
        let answers = crate::sched::par_map(&asked, |&(bodies, rest)| {
            let _span = hd_base::trace::span("phase", || {
                format!("link: emit units of {} bodies", bodies.len() / 4)
            });
            let request = env.emitter_request(chunk, bodies, rest)?;
            let mut talk = Talk {
                env,
                chunk,
                job: JobCtx::default(),
            };
            let mut stage = runner.code().map_err(|why| failed(&why))?;
            let units =
                selfhost::answer(&mut *stage, Asked::Units, request, &mut |q| talk.answer(q));
            units.map_err(|why| failed(&why))
        });
        let answers = answers.into_iter().collect::<StageResult<Vec<_>>>()?;
        let mut w = Writer::default();
        w.bytes
            .reserve_exact(answers.iter().map(|units| 4 + units.len()).sum());
        for units in answers {
            w.blob(&units);
            self.kept.made(w.bytes.len(), units);
        }
        self.kept.end(w.bytes.len());
        Ok(w.bytes)
    }

    /// The one request in `words`, which the job's own instance answers.
    fn request(&mut self, words: &[u8]) -> StageResult<Vec<u8>> {
        let mut r = Reader::new(words);
        let (bodies, rest) = (r.blob(), r.blob());
        if !r.ok() || !r.at_end() {
            return Err(another_form());
        }
        let request = self.env.emitter_request(self.chunk, bodies, rest)?;
        self.inner = Some(Talk {
            env: self.env,
            chunk: self.chunk,
            job: JobCtx::default(),
        });
        Ok(request)
    }
}
