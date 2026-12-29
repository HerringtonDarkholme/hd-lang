//! Thin driver shell for collection (`selfhost/src/program/coordinator.hd`):
//! packages the `COORDINATOR_COLLECT` / `COORDINATOR_OWN_ROOTS` jobs and
//! decodes the coordinator's response (`Collected`, `KeptBody` handles,
//! diagnostics, and counters). All recollection, red-green verification, and
//! bottom-up walks run inside the coordinator `opt` instance.

use std::sync::Arc;

use crate::tables::{TableWriter, Tables};
use crate::tir::{BodyKind, NONE, SourceAt, u32_of};
use hd_base::diag::Code;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, NotImplemented, Span, Stage, StageResult};

use super::collected::Collected;
use super::opt_stage::{COORDINATOR_COLLECT, COORDINATOR_OWN_ROOTS};
use super::own::kept::KeptBody;
use super::starts::Starts;
use super::{Env, Goal, Run, lock};

/// What a result says after its status of a program or an owned body
/// (`pkg.program.job`).
pub(super) const DONE: u8 = 0;
const BUG: u8 = 1;
const REFUSED: u8 = 2;
const LIMIT: u8 = 3;
const UNWRITTEN: u8 = 5;

/// Why there is no program to collect, for the user: a program that never
/// ends (`docs/compiler/back-half.md` §13.4), or with nothing to run.
pub(super) struct Refused {
    pub(super) code: Code,
    pub(super) message: String,
    /// Where the instruction or the declaration at fault stands, if any.
    pub(super) span: Option<Span>,
}

/// Words that follow their tables, whose rows they hold.
pub(super) struct Rows<'a> {
    tables: TableWriter<'a>,
    pub(super) words: Writer,
}

impl Rows<'_> {
    pub(super) fn def(&mut self, def: DefId) {
        let row = if def == DefId::NONE {
            NONE
        } else {
            self.tables.def(def)
        };
        self.words.u32(row);
    }

    pub(super) fn defs(&mut self, defs: &[DefId]) {
        self.words.len_of(defs);
        for &def in defs {
            self.def(def);
        }
    }

    pub(super) fn count(&mut self, n: usize) {
        self.words.u32(u32_of(n));
    }

    pub(super) fn column(&mut self, words: &[u32]) {
        self.words.len_of(words);
        for &word in words {
            self.words.u32(word);
        }
    }
}

fn body_kind(tag: u8) -> Option<BodyKind> {
    match tag {
        0 => Some(BodyKind::Fn),
        1 => Some(BodyKind::Init),
        2 => Some(BodyKind::TestCase),
        3 => Some(BodyKind::Fact),
        4 => Some(BodyKind::Default),
        5 => Some(BodyKind::DeriveInstance),
        6 => Some(BodyKind::Handle),
        _ => None,
    }
}

impl Run<'_> {
    /// Whether the next build may recollect this program: an input of a
    /// session has no next one, and std's own build and a fixture share nothing.
    pub(super) fn keeps_collections(&self) -> bool {
        self.session.is_none()
            && !matches!(self.goal, Goal::Fixture { .. })
            && self.package != "std"
    }
}

impl Env<'_> {
    /// Every instance that `starts` reaches, or why there is no program.
    pub(super) fn collect(&self, starts: &Starts) -> StageResult<Result<Collected, Refused>> {
        self.collect_with(starts, true)
    }

    /// Re-collects without recollection so source spans reflect current edits
    /// when reporting a link limit error on a recollected program.
    pub(super) fn collect_places(&self, starts: &Starts) -> Option<Collected> {
        self.collect_with(starts, false).ok()?.ok()
    }

    /// Owns plain roots `defs` in the coordinator (used by fixture builds to
    /// render `own` views for uninstantiated declarations).
    #[cfg(feature = "fixtures")]
    pub(super) fn own_roots(&self, defs: &[DefId]) -> StageResult<()> {
        if defs.is_empty() {
            return Ok(());
        }
        let mut job = Writer::default();
        job.u8(COORDINATOR_OWN_ROOTS);
        self.rows(&mut job, |rows| rows.defs(defs));
        let payload = self.run_coordinator(job.bytes).map_err(|why| {
            NotImplemented::bug(
                Stage::Collect,
                format!("the `opt` stage did not own roots: {why}"),
            )
        })?;
        let mut r = Reader::new(&payload);
        let own_error = r.str();
        if !own_error.is_empty() {
            self.p.note_own_error(own_error.to_owned());
        }
        self.absorb_counters(&mut r);
        Ok(())
    }

    fn collect_with(
        &self,
        starts: &Starts,
        allow_recollect: bool,
    ) -> StageResult<Result<Collected, Refused>> {
        let mut job = Writer::default();
        job.u8(COORDINATOR_COLLECT);
        job.u8(u8::from(allow_recollect));
        self.rows(&mut job, |rows| self.run.write_starts(self.p, starts, rows));
        let gates = &self.run.gates;
        let closed = !self.run.open_world() && gates.release && gates.optimized;
        job.u8(u8::from(closed));
        let payload = self.run_coordinator(job.bytes).map_err(|why| {
            NotImplemented::bug(
                Stage::Collect,
                format!("the `opt` stage did not collect: {why}"),
            )
        })?;
        self.finish_collect(&payload, starts).ok_or_else(|| {
            NotImplemented::bug(
                Stage::Collect,
                "the coordinator collect result does not read".to_owned(),
            )
        })?
    }

    fn finish_collect(
        &self,
        payload: &[u8],
        starts: &Starts,
    ) -> Option<StageResult<Result<Collected, Refused>>> {
        let mut r = Reader::new(payload);
        let moved = r.u8() != 0;
        let own_error = r.str();
        if !own_error.is_empty() {
            self.p.note_own_error(own_error.to_owned());
        }
        let result_arc;
        let result_bytes: &[u8] = if r.u8() != 0 {
            result_arc = self.run.blobs.get(r.u32())?;
            &result_arc
        } else {
            r.blob()
        };
        if result_bytes.is_empty() && !own_error.is_empty() {
            return Some(Err(NotImplemented::bug(
                Stage::Collect,
                own_error.to_owned(),
            )));
        }
        let t = self.run.tables(&mut r)?;
        let mut held = Vec::with_capacity(r.count());
        for _ in 0..held.capacity() {
            let def = t.def(r.u32())?;
            let blob = r.u32();
            let kind = body_kind(r.u8())?;
            let len = r.u32() as usize;
            held.push(Arc::new(KeptBody::from_blob(def, blob, kind, len)));
        }
        let item_count = r.count();
        if item_count > 0 {
            let mut owned = lock(&self.p.back.owned_items);
            for _ in 0..item_count {
                let def = t.def(r.u32())?;
                let blob = r.u32();
                let kind = body_kind(r.u8())?;
                let len = r.u32() as usize;
                owned
                    .entry(def)
                    .or_insert_with(|| Arc::new(KeptBody::from_blob(def, blob, kind, len)));
            }
        }
        let mut errors = Vec::with_capacity(r.count());
        for _ in 0..errors.capacity() {
            let stop_bytes = r.blob();
            let mut sr = Reader::new(stop_bytes);
            let status = sr.u8();
            errors.push(self.read_stop(status, &mut sr, &[])?);
        }
        self.absorb_counters(&mut r);
        if !r.ok() {
            return None;
        }
        let mut res_r = Reader::new(result_bytes);
        let mut made = self.read_program(&mut res_r, &held, &errors)?;
        if let Ok(Ok(program)) = &mut made {
            if starts.price.is_some() {
                program.cuts = (0..res_r.count()).map(|_| res_r.u32()).collect();
            }
            program.moved = moved;
        }
        res_r.ok().then_some(made)
    }

    fn absorb_counters(&self, r: &mut Reader<'_>) {
        let mut c = lock(&self.run.counters);
        for _ in 0..r.count() {
            c.bodies_owned.push(r.str().to_owned());
        }
        for _ in 0..r.count() {
            c.instances_owned.push(r.str().to_owned());
        }
        for _ in 0..r.count() {
            c.bodies_inlined.push(r.str().to_owned());
        }
        for _ in 0..r.count() {
            c.inlined_decoded.push(r.str().to_owned());
        }
        c.collected_bodies += r.u32() as usize;
        c.collected_again += r.u32() as usize;
        c.owned_serial_probes += r.u32() as usize;
        c.batched_inlines += r.u32() as usize;
        c.elaborated_verified += r.u32() as usize;
        c.uncached_owned += r.u32() as usize;
        c.stored_verified += r.u32() as usize;
    }

    fn read_program(
        &self,
        r: &mut Reader<'_>,
        held: &[Arc<KeptBody>],
        errors: &[NotImplemented],
    ) -> Option<StageResult<Result<Collected, Refused>>> {
        let status = r.u8();
        if status == DONE {
            let (program, made) = self.read_collected(r, held)?;
            let mut counters = lock(&self.run.counters);
            counters.uncached_owned += made;
            if self.run.gates.verify {
                counters.elaborated_verified += made;
            }
            drop(counters);
            return Some(Ok(Ok(program)));
        }
        if status == REFUSED {
            let (code, message) = (Code::named(r.str()), r.str().to_owned());
            let span = self.at_fault(&self.run.tables(r)?, r);
            return Some(Ok(Err(Refused {
                code,
                message,
                span,
            })));
        }
        Some(Err(self.read_stop(status, r, errors)?))
    }

    pub(super) fn read_stop(
        &self,
        status: u8,
        r: &mut Reader<'_>,
        errors: &[NotImplemented],
    ) -> Option<NotImplemented> {
        let error = match status {
            BUG => NotImplemented::bug(Stage::Collect, r.str()),
            UNWRITTEN => NotImplemented::new(Stage::Collect, r.str()),
            LIMIT => NotImplemented::limit(Stage::Emit, Code::named(r.str()), r.str()),
            _ => errors.get(r.u32() as usize)?.clone(),
        };
        let span = self.at_fault(&self.run.tables(r)?, r);
        Some(match span {
            Some(span) if error.span.is_none() => error.at(span),
            _ => error,
        })
    }

    fn at_fault(&self, t: &Tables, r: &mut Reader<'_>) -> Option<Span> {
        self.source_span(SourceAt {
            item: t.def(r.u32())?,
            derived: r.u8() != 0,
            node: hd_base::NodeIdx::from_raw(r.u32()),
        })
    }

    /// Writes tables, then the words `write` gives with their rows.
    pub(super) fn rows<T>(&self, w: &mut Writer, write: impl FnOnce(&mut Rows<'_>) -> T) -> T {
        let mut rows = Rows {
            tables: self.run.blank(),
            words: Writer::default(),
        };
        let out = write(&mut rows);
        let Rows { tables, words } = rows;
        tables.write(w);
        w.bytes.extend(words.bytes);
        out
    }

    /// What the build says once (`pkg.mono.asked.read_start`).
    pub(super) fn start(&self, rows: &mut Rows<'_>) {
        let run = self.run;
        let w = &mut rows.words;
        w.u8(u8::from(run.checked()));
        w.u8(u8::from(run.report()));
        w.len_of(&run.table.roots);
        for (root, package) in run.table.roots.iter().zip(&run.table.packages) {
            w.str(root);
            w.str(&hd_project::package_ident(package));
        }
        w.u8(u8::from(run.single_file));
    }
}
