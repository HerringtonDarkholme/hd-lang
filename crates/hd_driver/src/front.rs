//! Thin Rust host for the front half of a compilation run (#3384):
//! zero-copy opaque blob arena (`Blobs`), cache/record/file I/O, parallel
//! worker thread pool (`Board`), read-only `SharedBoard`, and decoding of
//! the coordinator's single `FrontDone` reply directly into `Output`.
//!
//! All module discovery, red-green scheduling, diagnostic placement, host
//! declaration checks, capability checks, editor queries, doc scopes, test
//! planning, and REPL session leaves run in `selfhost/src/front/coordinator.hd`.
//!
//! Cost: O(1) blob handles per unchanged module/unit (zero payload copies
//! across Wasm), one lock/wakeup per dispatched job, and one linear decode of
//! `FrontDone`.

#[cfg(feature = "threads")]
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Arc, Condvar, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};

use hd_base::diag::DiagBuf;
use hd_base::syntax::columns::File;
use hd_base::wire::{Reader, Writer};
use hd_base::work::{Counter, add};
use hd_base::{
    BuildProfile, DefId, FileId, Hash128, HashSet, ModuleId, NodeIdx, NotImplemented, Span, Stage,
    UnitId,
};
use hd_cache::{CacheStore, EntryKind};
use hd_project::{
    Module, ModuleTable, PackageIn, Role, Scope, ShownRoot, SourceEntry, SourceSet, Unit, role_of,
};

use crate::diagnostics::decode as decode_diags;
use crate::host_declarations::HostPackage;
use crate::ide::Ask;
use crate::session::Session;
use crate::values::CachePlace;
use crate::{
    CacheSection, CheckOut, CheckOutput, Counters, Entry, Executor, Goal, Host, InitRun, Output,
    Owed, Packages, Plans, Run, SourceFlags, TestCase, TestProgram, Texts, lock, par_files,
    selfhost, u32_of,
};

pub(crate) const NOWHERE: Span = Span {
    file: FileId::from_raw(u32::MAX),
    lo: 0,
    hi: 0,
};
pub(crate) const NO_ROWS: [u8; 4] = [0; 4];

/// The file of a test case, and how a manifest names a capability that it needs.
pub type CaseNeed = (String, Vec<String>);

/// A test case of the plan, with its module and its body's item there.
#[derive(Clone)]
pub(crate) struct Planned {
    pub(crate) module: usize,
    pub(crate) item: String,
    pub(crate) case: TestCase,
}

impl CheckOut {
    pub(crate) const FLOW: usize = 5;
    pub(crate) fn has_errors(&self) -> bool {
        self.found & 2 != 0
    }
    pub(crate) fn initializes(&self) -> bool {
        self.found & 64 != 0
    }
}

/// A unit's interface as its row holds it. Zero-copy `CacheSection` slices.
#[derive(Clone, Debug)]
pub(crate) struct HeldIface {
    pub(crate) sections: Vec<CacheSection>,
    pub(crate) broken: Vec<u8>,
    pub(crate) deep: Hash128,
    pub(crate) loose: bool,
}
impl PartialEq for HeldIface {
    fn eq(&self, o: &Self) -> bool {
        (&self.sections, &self.broken, self.deep) == (&o.sections, &o.broken, o.deep)
    }
}
impl Eq for HeldIface {}
impl HeldIface {
    pub(crate) fn digest(&self) -> &[u8] {
        &self.sections[7]
    }
}

/// The two hashes that back-half keys read from the front half's settings.
#[derive(Clone, Copy, Default)]
pub(crate) struct Decided {
    pub(crate) package: Hash128,
    pub(crate) settings: Hash128,
}

fn rlock<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(PoisonError::into_inner)
}
fn wlock<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(PoisonError::into_inner)
}
fn r_opt(r: &mut Reader<'_>) -> Option<String> {
    (r.u8() != 0).then(|| r.str().to_owned())
}
pub(crate) fn r_strs(r: &mut Reader<'_>) -> Vec<String> {
    (0..r.count()).map(|_| r.str().to_owned()).collect()
}
fn r_u32s(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}
fn r_u16(r: &mut Reader<'_>) -> u16 {
    u16::from_le_bytes([r.u8(), r.u8()])
}
fn w_opt(w: &mut Writer, s: Option<&str>) {
    w.u8(u8::from(s.is_some()));
    if let Some(s) = s {
        w.str(s);
    }
}
fn w_strs(w: &mut Writer, xs: &[String]) {
    w.len_of(xs);
    for s in xs {
        w.str(s);
    }
}
pub(crate) fn w_u32s(w: &mut Writer, xs: &[u32]) {
    w.len_of(xs);
    for &x in xs {
        w.u32(x);
    }
}

fn entry_kind(tag: u8) -> Option<EntryKind> {
    const KINDS: [EntryKind; 5] = [
        EntryKind::Parse,
        EntryKind::Check,
        EntryKind::Lint,
        EntryKind::Uses,
        EntryKind::Graph,
    ];
    KINDS.get(tag as usize).copied()
}

/// Zero-copy opaque blob arena (`BlobId` is 1-based; 0 denotes empty).
#[derive(Default)]
pub(crate) struct Blobs(RwLock<Vec<CacheSection>>);

fn empty_section() -> CacheSection {
    static EMPTY: OnceLock<Arc<[u8]>> = OnceLock::new();
    CacheSection::whole(Arc::clone(EMPTY.get_or_init(|| Arc::from(&[][..]))))
}

impl Blobs {
    fn push(&self, s: CacheSection) -> u32 {
        if s.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.0);
        g.push(s);
        u32_of(g.len())
    }
    pub(crate) fn push_bytes(&self, b: &[u8]) -> u32 {
        if b.is_empty() {
            0
        } else {
            self.push(CacheSection::whole(Arc::from(b)))
        }
    }
    pub(crate) fn get(&self, id: u32) -> CacheSection {
        if id == 0 {
            return empty_section();
        }
        rlock(&self.0)
            .get(id as usize - 1)
            .cloned()
            .unwrap_or_else(empty_section)
    }
    fn split_row(&self, id: u32, off: usize, len: usize) -> Option<Vec<CacheSection>> {
        let whole = self.get(id);
        let (mut r, base, mut out) = (
            Reader::new(whole.get(off..off.checked_add(len)?)?),
            whole.range.start + off,
            Vec::new(),
        );
        while !r.at_end() {
            let (start, n) = (base + r.pos() + 4, r.blob().len());
            if !r.ok() {
                return None;
            }
            out.push(CacheSection {
                bytes: Arc::clone(&whole.bytes),
                range: start..start + n,
            });
        }
        Some(out)
    }
    fn pack(&self, ids: &[u32]) -> (u32, u32) {
        let secs: Vec<_> = ids.iter().map(|&id| self.get(id)).collect();
        let mut w = Writer {
            bytes: Vec::with_capacity(secs.iter().map(|s| 4 + s.len()).sum()),
        };
        for s in &secs {
            w.blob(s);
        }
        let len = u32_of(w.bytes.len());
        (self.push(CacheSection::whole(w.bytes.into())), len)
    }
}

/// Registers `sections` zero-copy in `blobs`, writing `(id, len)` and, for bits
/// set in `peek_mask`, `(nonzero, head[..min(len, 32)])`.
pub(crate) fn write_sections(
    w: &mut Writer,
    blobs: &Blobs,
    sections: impl IntoIterator<Item = CacheSection>,
    peek_mask: u16,
) {
    let sections: Vec<_> = sections.into_iter().collect();
    w.len_of(&sections);
    for (i, s) in sections.into_iter().enumerate() {
        let len = u32_of(s.len());
        let head = (i < 16 && ((peek_mask >> i) & 1 != 0))
            .then(|| (s.iter().any(|&b| b != 0), s[..s.len().min(32)].to_vec()));
        w.u32(blobs.push(s));
        w.u32(len);
        if let Some((nz, h)) = head {
            w.u8(u8::from(nz));
            w.blob(&h);
        }
    }
}

/// Deduplicating parse cache shared across coordinator and workers.
#[derive(Default)]
enum Parsed {
    #[default]
    Not,
    Running,
    Kept(Result<Arc<File>, NotImplemented>),
}

#[derive(Default)]
struct FileParse {
    state: Mutex<Parsed>,
    ended: Condvar,
}

struct Parsing<'a> {
    file: &'a FileParse,
    len: u32,
    ended: bool,
}
impl Parsing<'_> {
    fn keep(mut self, res: Result<Arc<File>, NotImplemented>) {
        self.ended = true;
        *lock(&self.file.state) = Parsed::Kept(res);
        self.file.ended.notify_all();
    }
}
impl Drop for Parsing<'_> {
    fn drop(&mut self) {
        if !self.ended {
            *lock(&self.file.state) = Parsed::Not;
            self.file.ended.notify_all();
        }
    }
}

struct ParseCache {
    parses: Vec<FileParse>,
    found: Vec<AtomicBool>,
}
impl ParseCache {
    fn new(n: usize) -> Self {
        Self {
            parses: (0..n).map(|_| FileParse::default()).collect(),
            found: (0..n).map(|_| AtomicBool::new(false)).collect(),
        }
    }
    fn settled(&self, m: usize) -> std::sync::MutexGuard<'_, Parsed> {
        self.parses[m]
            .ended
            .wait_while(lock(&self.parses[m].state), |p| {
                matches!(p, Parsed::Running)
            })
            .unwrap_or_else(PoisonError::into_inner)
    }
    fn file(
        &self,
        stages: &selfhost::Session,
        m: usize,
        text: &str,
        path: &str,
    ) -> Result<Arc<File>, NotImplemented> {
        loop {
            if let Parsed::Kept(f) = &*self.settled(m) {
                return f.clone();
            }
            let mut inst = stages.hold()?;
            let mut s = lock(&self.parses[m].state);
            if !matches!(*s, Parsed::Not) {
                continue;
            }
            *s = Parsed::Running;
            drop(s);
            let p = Parsing {
                file: &self.parses[m],
                len: u32_of(text.len()),
                ended: false,
            };
            let f = inst.file(text, path).map(Arc::new);
            p.keep(f.clone());
            return f;
        }
    }
    fn source(&self, m: usize, text: &str, want: bool) -> (Option<Parsing<'_>>, Vec<u8>) {
        let mut s = self.settled(m);
        match &*s {
            Parsed::Kept(Ok(f)) => (None, selfhost::parsed(|out| f.write(text, out))),
            Parsed::Not if want => {
                *s = Parsed::Running;
                (
                    Some(Parsing {
                        file: &self.parses[m],
                        len: u32_of(text.len()),
                        ended: false,
                    }),
                    selfhost::source(text, selfhost::Wanted::Yes),
                )
            }
            _ => (None, selfhost::source(text, selfhost::Wanted::No)),
        }
    }
}

/// Deduplicates building std's import index across parallel workers.
#[derive(Default)]
struct IndexJob {
    building: Mutex<bool>,
    ended: Condvar,
}
struct BuildingIndex<'a>(&'a IndexJob);
impl Drop for BuildingIndex<'_> {
    fn drop(&mut self) {
        *lock(&self.0.building) = false;
        self.0.ended.notify_all();
    }
}

/// Read-only board published by coordinator for parallel workers and lazy post-front calls.
type IfaceEntry = ([u32; 6], Hash128, Vec<u8>);

#[derive(Default)]
struct SharedBoard {
    project: OnceLock<Vec<u8>>,
    ifaces: RwLock<Vec<Option<IfaceEntry>>>,
    checks: RwLock<Vec<[u32; 3]>>,
    lists: [Mutex<Vec<u32>>; 2],
    has_errors: AtomicBool,
}

impl SharedBoard {
    fn worker_get(&self, blobs: &Blobs, r: &mut Reader<'_>) -> Vec<u8> {
        match r.u8() {
            0 => self.project.get().cloned().unwrap_or_default(),
            tag @ (1 | 2) => {
                if tag == 1 {
                    add(Counter::StageInterfaces, 1);
                }
                let g = rlock(&self.ifaces);
                let Some(Some((b, _, tail))) = g.get(r.u32() as usize) else {
                    return Vec::new();
                };
                let mut w = Writer::default();
                w.blob(&blobs.get(b[0]));
                if tag == 2 {
                    w.bytes.extend_from_slice(&blobs.get(b[1]));
                } else {
                    for &id in &b[2..4] {
                        w.bytes.extend_from_slice(&blobs.get(id));
                    }
                    let b4 = (b[4] != 0).then(|| blobs.get(b[4]));
                    w.bytes.extend_from_slice(b4.as_deref().unwrap_or(&NO_ROWS));
                    w.bytes.extend_from_slice(&blobs.get(b[5]));
                    w.bytes.extend_from_slice(tail);
                }
                w.bytes
            }
            4 => {
                let g = rlock(&self.ifaces);
                let Some(Some((_, deep, _))) = g.get(r.u32() as usize) else {
                    return vec![0];
                };
                let mut w = Writer::default();
                w.u8(1);
                w.hash(*deep);
                w.bytes
            }
            tag @ (5 | 6) => {
                let (g, from) = (lock(&self.lists[usize::from(tag - 5)]), r.u32() as usize);
                let mut w = Writer::default();
                for &u in &g[from.min(g.len())..] {
                    w.u32(u);
                }
                w.bytes
            }
            7 => {
                let (m, slot) = (r.u32() as usize, r.u8() as usize);
                let id = rlock(&self.checks)
                    .get(m)
                    .and_then(|s| s.get(slot))
                    .copied()
                    .unwrap_or(0);
                if id == 0 {
                    Vec::new()
                } else {
                    blobs.get(id).to_vec()
                }
            }
            8 => {
                if self.has_errors.load(Ordering::Relaxed) {
                    vec![1]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}

/// Worker thread mailboxes.
type Mail = (u32, String, Vec<u8>);

#[derive(Default)]
struct Boxes {
    jobs: BTreeMap<usize, Mail>,
    ended: Vec<(u32, Vec<u8>)>,
    #[cfg(feature = "threads")]
    closed: bool,
    stopped: bool,
    #[cfg(feature = "threads")]
    panic: Option<Box<dyn Any + Send>>,
}

struct Board {
    boxes: Mutex<Boxes>,
    mail: Vec<Condvar>,
    ended: Condvar,
}
impl Board {
    fn new(n: usize) -> Self {
        Self {
            boxes: Mutex::default(),
            mail: (0..n).map(|_| Condvar::new()).collect(),
            ended: Condvar::new(),
        }
    }
    #[cfg(feature = "threads")]
    fn next(&self, w: usize) -> Option<Mail> {
        let mut b = lock(&self.boxes);
        loop {
            if b.closed || b.stopped {
                return None;
            }
            if let Some(job) = b.jobs.remove(&w) {
                return Some(job);
            }
            b = self.mail[w].wait(b).unwrap_or_else(PoisonError::into_inner);
        }
    }
    fn wait(&self) -> Vec<u8> {
        let mut b = self
            .ended
            .wait_while(lock(&self.boxes), |b| b.ended.is_empty() && !b.stopped)
            .unwrap_or_else(PoisonError::into_inner);
        let mut w = Writer::default();
        if !b.stopped {
            for (k, ans) in std::mem::take(&mut b.ended) {
                w.u32(k);
                w.blob(&ans);
            }
        }
        w.bytes
    }
    #[cfg(feature = "threads")]
    fn answer(&self, k: u32, ans: Option<Vec<u8>>) {
        let mut b = lock(&self.boxes);
        match ans {
            Some(a) => b.ended.push((k, a)),
            None => b.stopped = true,
        }
        self.ended.notify_one();
    }
}

/// Per-job RAII guards so claims are released on trap or failure.
#[derive(Default)]
struct JobCtx<'a> {
    name: String,
    _span: Option<hd_base::trace::Span>,
    started: u64,
    parsing: Option<Parsing<'a>>,
    index: Option<BuildingIndex<'a>>,
    failed: Option<NotImplemented>,
    owed: Vec<Owed<'a>>,
}

/// Lifetime-free front resources kept on `Run` for lazy post-front calls
/// (`template_plans`, `declaration`, `node`). Keeping this `'static` preserves
/// `Run<'a>` covariance over `'a`.
pub(crate) struct FrontKeep {
    stages: selfhost::Session,
    blobs: Blobs,
    shared: SharedBoard,
    parses: OnceLock<ParseCache>,
    index_entry: OnceLock<Option<CacheSection>>,
    index_job: IndexJob,
}

fn index_key(std_hash: Hash128) -> Hash128 {
    let mut k = hd_base::StableHasher::new("import-index");
    k.hash(std_hash);
    k.finish()
}

/// Coordinator-only context passed into the unified `FrontKeep::serve` dispatcher.
struct CoordCtx<'a, 's, 'c> {
    board: &'c Board,
    sets: &'c [&'a dyn SourceSet],
    listed: &'c [Vec<SourceEntry>],
    own: &'c RefCell<Option<JobCtx<'s>>>,
    parallel: bool,
}

struct FrontState<'a> {
    host: &'a Host<'a>,
    toolchain: Hash128,
    declaration_sources: Vec<&'a dyn SourceSet>,
    session: Option<&'a Session>,
    failed_inputs: Vec<u32>,
    keep: Arc<FrontKeep>,
    texts: OnceLock<Texts<'a>>,
    stage_stop: Mutex<Option<(Stage, NotImplemented)>>,
    counters: Mutex<Box<Counters>>,
}

impl FrontState<'_> {
    fn stop_err(&self) -> bool {
        self.host.std.has_read_errors() || self.texts.get().is_some_and(|t| t.changed().is_some())
    }
    fn count_task(&self, kind: &'static str, started: u64) {
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind).or_default() += 1;
        *c.stage_ns.entry(kind).or_default() += self.host.clock.now_ns().saturating_sub(started);
    }
}

impl FrontKeep {
    pub(crate) fn end_stages(&self) {
        self.stages.end();
    }

    fn held_index<'a>(&'a self, host: &'a Host<'_>, toolchain: Hash128) -> Option<&'a [u8]> {
        host.std.held_import_index().or_else(|| {
            self.index_entry
                .get_or_init(|| {
                    let key = index_key(host.std.hash);
                    let Some(b) = host.store.get(EntryKind::Graph, &key) else {
                        host.store.abandon(EntryKind::Graph, &key);
                        return None;
                    };
                    crate::cache_sections(&b, key, toolchain)?
                        .into_iter()
                        .next()
                })
                .as_deref()
        })
    }

    /// Single unified binary host dispatcher for coordinator, workers, and lazy post-front calls.
    #[allow(clippy::too_many_arguments)]
    fn serve<'a, 's>(
        &'s self,
        host: &'s Host<'a>,
        toolchain: Hash128,
        texts: Option<&Texts<'a>>,
        state: Option<&'s FrontState<'a>>,
        coord: Option<&CoordCtx<'a, 's, '_>>,
        job: &mut JobCtx<'s>,
        req: &[u8],
        want_cols: bool,
    ) -> Vec<u8> {
        let stop_err = state.map_or_else(|| host.std.has_read_errors(), FrontState::stop_err);
        let mut r = Reader::new(req);
        match r.u8() {
            1 => {
                if let (Some(st), Some(co)) = (state, coord) {
                    let sources: Vec<(u16, String)> = (0..r.count())
                        .filter_map(|_| {
                            let (p, at) = (r.u32() as usize, r.u32() as usize);
                            Some((
                                u16::try_from(p).ok()?,
                                co.listed.get(p)?.get(at)?.path.clone(),
                            ))
                        })
                        .collect();
                    let n = sources.len();
                    let _ = st.texts.set(Texts::lazy(&sources, co.sets));
                    let _ = self.parses.set(ParseCache::new(n));
                }
            }
            2 => {
                if let Some(co) = coord {
                    return co
                        .sets
                        .get(r.u32() as usize)
                        .and_then(|s| skim_key(toolchain, *s))
                        .and_then(|k| CachePlace::new(toolchain, k, false).read(host.store))
                        .unwrap_or_default();
                }
            }
            3 => {
                if let Some(co) = coord {
                    let (p, bytes) = (r.u32() as usize, r.blob());
                    if !stop_err
                        && let Some(k) = co.sets.get(p).and_then(|s| skim_key(toolchain, *s))
                    {
                        CachePlace::new(toolchain, k, false).write(host.store, bytes);
                    }
                }
            }
            4 => {
                if let (Some(co), Some((texts, parses))) = (coord, texts.zip(self.parses.get())) {
                    let wanted: Vec<usize> =
                        r_u32s(&mut r).into_iter().map(|m| m as usize).collect();
                    let mut w = Writer::default();
                    w.u8(if co.parallel { 1 } else { 2 });
                    if co.parallel {
                        for skim in par_files(host.executor, &wanted, |m| {
                            let (pkg, path) = texts.source_of(m)?;
                            if let Some(k) = co.sets[usize::from(pkg)].precomputed_skim(path) {
                                return Some(k.to_vec());
                            }
                            Some(
                                parses
                                    .file(&self.stages, m, &texts[m], path)
                                    .ok()?
                                    .skim()
                                    .to_vec(),
                            )
                        }) {
                            match skim {
                                Some(b) => {
                                    w.u8(1);
                                    w.blob(&b);
                                }
                                None => w.u8(0),
                            }
                        }
                    } else {
                        for m in wanted {
                            let Some((pkg, path)) = texts.source_of(m) else {
                                w.u8(0);
                                continue;
                            };
                            if let Some(k) = co.sets[usize::from(pkg)].precomputed_skim(path) {
                                w.u8(1);
                                w.blob(k);
                            } else {
                                add(Counter::StageParses, 1);
                                w.u8(2);
                                w.blob(texts[m].as_bytes());
                            }
                        }
                    }
                    return w.bytes;
                }
                return vec![0];
            }
            6 => {
                let (id, off, len) = (r.u32(), r.u32() as usize, r.u32() as usize);
                let s = self.blobs.get(id);
                let sl = if len == u32::MAX as usize {
                    s.get(off..)
                } else {
                    s.get(off..off.saturating_add(len))
                };
                return sl.unwrap_or_default().to_vec();
            }
            7 => {
                let (id, len) = self.blobs.pack(&r_u32s(&mut r));
                let mut w = Writer::default();
                w.u32(id);
                w.u32(len);
                return w.bytes;
            }
            8 => {
                let pack_row = r.u8() != 0;
                let ids: Vec<u32> = (0..r.count())
                    .map(|_| self.blobs.push_bytes(r.blob()))
                    .collect();
                let (rb, rl) = if pack_row {
                    self.blobs.pack(&ids)
                } else {
                    (0, 0)
                };
                let mut w = Writer::default();
                w.u32(rb);
                w.u32(rl);
                w_u32s(&mut w, &ids);
                return w.bytes;
            }
            9 => {
                if let (Some(st), Some(kind)) = (state, entry_kind(r.u8())) {
                    let (key, owe, mask) = (r.hash(), r.u8() != 0, r_u16(&mut r));
                    let secs = host
                        .store
                        .get(kind, &key)
                        .and_then(|b| crate::cache_sections(&b, key, toolchain));
                    add(Counter::EntryLookups, 1);
                    let mut c = lock(&st.counters);
                    *if secs.is_some() {
                        c.hits.entry(kind.as_str())
                    } else {
                        c.misses.entry(kind.as_str())
                    }
                    .or_default() += 1;
                    drop(c);
                    let Some(secs) = secs else {
                        if owe {
                            job.owed.push(Owed {
                                store: host.store,
                                kind,
                                key,
                            });
                        }
                        return vec![0];
                    };
                    let mut w = Writer::default();
                    w.u8(1);
                    write_sections(&mut w, &self.blobs, secs, mask);
                    return w.bytes;
                }
            }
            10 => {
                if let Some(kind) = entry_kind(r.u8()) {
                    let (key, n) = (r.hash(), r.count());
                    let (mut refs, mut ids) = (Vec::with_capacity(n), Vec::with_capacity(n));
                    for i in 0u16..u16::try_from(n).unwrap_or(u16::MAX) {
                        let b = r.blob();
                        refs.push((i, 0u32, b));
                        ids.push(self.blobs.push_bytes(b));
                    }
                    if stop_err {
                        host.store.abandon(kind, &key);
                    } else {
                        host.store.put(
                            kind,
                            &key,
                            &hd_cache::encode_entry(kind, crate::LAYOUT, key, toolchain, 0, &refs),
                        );
                    }
                    let mut w = Writer::default();
                    w_u32s(&mut w, &ids);
                    return w.bytes;
                }
            }
            11 => {
                let (rec, off, len, mask) =
                    (r.u32(), r.u32() as usize, r.u32() as usize, r_u16(&mut r));
                let Some(secs) = self.blobs.split_row(rec, off, len) else {
                    return vec![0];
                };
                let mut w = Writer::default();
                w.u8(1);
                write_sections(&mut w, &self.blobs, secs, mask);
                return w.bytes;
            }
            15 => {
                let Some(bytes) = CachePlace::new(toolchain, r.hash(), false).held(host.store)
                else {
                    return vec![0];
                };
                let mut rr = Reader::new(&bytes);
                let (index, start) = (rr.blob().to_vec(), rr.pos());
                if !rr.ok() {
                    return vec![0];
                }
                let mut w = Writer::default();
                w.u8(1);
                w.u32(self.blobs.push(bytes));
                w.u32(u32_of(start));
                w.blob(&index);
                return w.bytes;
            }
            16 => {
                let (key, old_blob, old_start, mut changed, index) =
                    (r.hash(), r.u32(), r.u32() as usize, r.u8() != 0, r.blob());
                let old_sec = (old_blob != 0).then(|| self.blobs.get(old_blob));
                let mut pieces = Vec::new();
                for _ in 0..r.count() {
                    if r.u8() == 0 {
                        let (from, len) = (r.u32() as usize, r.u32() as usize);
                        if let Some(o) = &old_sec {
                            let s = o.range.start + old_start + from;
                            pieces.push(CacheSection {
                                bytes: Arc::clone(&o.bytes),
                                range: s..s + len,
                            });
                        }
                    } else {
                        let made = self.blobs.get(r.u32());
                        if r.u8() != 0 {
                            let (from, len) = (r.u32() as usize, r.u32() as usize);
                            changed |= old_sec
                                .as_ref()
                                .and_then(|o| o.get(old_start + from..old_start + from + len))
                                != Some(&*made);
                        }
                        pieces.push(made);
                    }
                }
                if changed && !stop_err {
                    let mut w = Writer {
                        bytes: Vec::with_capacity(
                            4 + index.len() + pieces.iter().map(|p| p.len()).sum::<usize>(),
                        ),
                    };
                    w.blob(index);
                    for p in &pieces {
                        w.bytes.extend_from_slice(p);
                    }
                    CachePlace::new(toolchain, key, false).write(host.store, &w.bytes);
                }
            }
            17 => {
                let m = r.u32() as usize;
                return texts
                    .and_then(|t| (m < t.len()).then(|| t[m].as_bytes().to_vec()))
                    .unwrap_or_default();
            }
            18 => {
                let m = r.u32() as usize;
                let Some((t, p)) = texts.zip(self.parses.get()) else {
                    return Vec::new();
                };
                let (parsing, ans) = p.source(m, &t[m], want_cols);
                if parsing.is_some() {
                    job.parsing = parsing;
                }
                return ans;
            }
            19 => {
                let _m = r.u32();
                if let Some(p) = job.parsing.take() {
                    let res = File::of(p.len, r.blob().to_vec())
                        .map(Arc::new)
                        .map_err(|e| {
                            NotImplemented::bug(Stage::Parse, format!("a file does not read: {e}"))
                        });
                    let err = res.as_ref().err().cloned();
                    if err.is_none() {
                        p.keep(res);
                    }
                    job.failed = err.or(job.failed.take());
                }
            }
            22 => loop {
                if let Some(rows) = self.held_index(host, toolchain) {
                    return rows.to_vec();
                }
                let taken = std::mem::replace(&mut *lock(&self.index_job.building), true);
                if !taken {
                    job.index = Some(BuildingIndex(&self.index_job));
                    return Vec::new();
                }
                drop(
                    self.index_job
                        .ended
                        .wait_while(lock(&self.index_job.building), |b| *b),
                );
            },
            23 => {
                let rows = r.blob();
                host.std.keep_import_index(rows.into());
                let key = index_key(host.std.hash);
                if stop_err {
                    host.store.abandon(EntryKind::Graph, &key);
                } else {
                    host.store.put(
                        EntryKind::Graph,
                        &key,
                        &hd_cache::encode_entry(
                            EntryKind::Graph,
                            crate::LAYOUT,
                            key,
                            toolchain,
                            0,
                            &[(0, 0, rows)],
                        ),
                    );
                }
                job.index = None;
            }
            24 => {
                if let Some(st) = state {
                    return match r.u8() {
                        0 => host.sources.read("hd.toml").map_or_default(|b| b.to_vec()),
                        1 => {
                            let listed = st
                                .declaration_sources
                                .get(r.u32() as usize)
                                .map_or_default(|s| s.list());
                            let mut w = Writer::default();
                            w.len_of(&listed);
                            for e in &listed {
                                w.str(&e.path);
                            }
                            w.bytes
                        }
                        2 => {
                            let (p, path) = (r.u32() as usize, r.str());
                            st.declaration_sources
                                .get(p)
                                .and_then(|s| s.read(path))
                                .map_or_default(|b| b.to_vec())
                        }
                        _ => Vec::new(),
                    };
                }
            }
            25 => {
                if let Some(st) = state {
                    return Session::serve(st.session, &st.failed_inputs, &self.blobs, &mut r);
                }
            }
            26 => return if stop_err { vec![1] } else { Vec::new() },
            27 => {
                const CTRS: [Counter; 6] = [
                    Counter::DiscoveredFiles,
                    Counter::StageJobs,
                    Counter::StageParses,
                    Counter::StageIfaces,
                    Counter::StageInterfaces,
                    Counter::StageBodies,
                ];
                add(CTRS[(r.u8() as usize).min(5)], r.u64());
            }
            29 => {
                let _ = self.shared.project.set(r.blob().to_vec());
            }
            30 => {
                while !r.at_end() {
                    match r.u8() {
                        0 => {
                            let (u, loose, deep) = (r.u32() as usize, r.u8() != 0, r.hash());
                            let entry = (
                                [r.u32(), r.u32(), r.u32(), r.u32(), r.u32(), r.u32()],
                                deep,
                                r.blob().to_vec(),
                            );
                            let mut g = wlock(&self.shared.ifaces);
                            if g.len() <= u {
                                g.resize_with(u + 1, || None);
                            }
                            g[u] = Some(entry);
                            drop(g);
                            if loose {
                                lock(&self.shared.lists[0]).push(u32_of(u));
                            }
                        }
                        1 => {
                            let (m, slots) = (r.u32() as usize, [r.u32(), r.u32(), r.u32()]);
                            let mut g = wlock(&self.shared.checks);
                            if g.len() <= m {
                                g.resize(m + 1, [0; 3]);
                            }
                            g[m] = slots;
                        }
                        2 => {
                            let u = r.u32();
                            if let Some(p) = self.parses.get() {
                                for m in r_u32s(&mut r) {
                                    let m = m as usize;
                                    if !p.found.get(m).is_some_and(|f| f.load(Ordering::Relaxed))
                                        && let Some(fp) = p.parses.get(m)
                                    {
                                        let mut s = lock(&fp.state);
                                        if matches!(*s, Parsed::Kept(Ok(_))) {
                                            *s = Parsed::Not;
                                        }
                                    }
                                }
                            }
                            lock(&self.shared.lists[1]).push(u);
                        }
                        3 => {
                            if let Some(p) = self.parses.get()
                                && let Some(f) = p.found.get(r.u32() as usize)
                            {
                                f.store(true, Ordering::Relaxed);
                            }
                        }
                        _ => break,
                    }
                }
            }
            31 => {
                let (m, slots) = (r.u32() as usize, [r.u32(), r.u32(), r.u32()]);
                let mut g = wlock(&self.shared.checks);
                if g.len() <= m {
                    g.resize(m + 1, [0; 3]);
                }
                g[m] = slots;
            }
            32 => self.shared.has_errors.store(true, Ordering::Relaxed),
            33 => {
                if let Some(co) = coord {
                    let (w, k, name, payload) = (
                        r.u32() as usize,
                        r.u32(),
                        r.str().to_owned(),
                        r.blob().to_vec(),
                    );
                    if co.parallel {
                        lock(&co.board.boxes).jobs.insert(w, (k, name, payload));
                        co.board.mail[w].notify_one();
                    } else {
                        *co.own.borrow_mut() = Some(JobCtx {
                            _span: Some(hd_base::trace::span("task", || name.clone())),
                            started: host.clock.now_ns(),
                            name,
                            ..JobCtx::default()
                        });
                    }
                }
            }
            34 => {
                if let Some(co) = coord {
                    return co.board.wait();
                }
            }
            35 => return self.shared.worker_get(&self.blobs, &mut r),
            36 => {
                if let (Some(st), Some(co)) = (state, coord) {
                    let ok = co.own.borrow_mut().take().is_some_and(|mut j| {
                        if let Some(bug) = j.failed.take() {
                            lock(&st.stage_stop).get_or_insert((bug.stage, bug));
                            return false;
                        }
                        if st.stop_err() {
                            return false;
                        }
                        st.count_task(kind_of(&j.name).0, j.started);
                        true
                    });
                    return if ok { vec![1] } else { Vec::new() };
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn post_job<R>(
        &self,
        host: &Host<'_>,
        toolchain: Hash128,
        texts: &Texts<'_>,
        f: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let (mut inst, mut job) = (self.stages.hold()?, JobCtx::default());
        let ran = f(&mut inst, &mut |req| {
            self.serve(
                host,
                toolchain,
                Some(texts),
                None,
                None,
                &mut job,
                req,
                true,
            )
        });
        match job.failed.take() {
            Some(bug) => Err(bug),
            None => ran,
        }
    }
}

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
    NotImplemented::bug(
        kind_of(name).1,
        format!("the front stage failed on the job `{name}`: {why}"),
    )
}

/// Back-half inputs carried on `Run` only when `Collect` / `Link` or TIR render runs.
pub(crate) struct FrontBack {
    pub(crate) keep: Arc<FrontKeep>,
    pub(crate) go_on: bool,
    pub(crate) decided: Decided,
    pub(crate) build_id: u64,
    pub(crate) program_key: Option<Hash128>,
    pub(crate) table: ModuleTable,
    pub(crate) mod_flags: Vec<u8>,
    pub(crate) test_uses: Vec<Vec<ModuleId>>,
    pub(crate) deps: Vec<Vec<ModuleId>>,
    pub(crate) iface: Vec<Option<HeldIface>>,
    pub(crate) check: Vec<Option<CheckOut>>,
    pub(crate) init_runs: Vec<Vec<Vec<InitRun>>>,
    pub(crate) repl_sorted: Vec<(u32, usize, bool)>,
    pub(crate) host_owners: Vec<u8>,
    pub(crate) test_plan: Vec<Planned>,
    pub(crate) tir_render: Vec<(usize, CacheSection, CacheSection, CacheSection)>,
    pub(crate) leaves: Option<Session>,
}

/// Decoded front-half output: `out` is ready for front-only callers; `back` is
/// populated only when the back half (`Collect` / `Link`) or TIR render runs.
pub(crate) struct FrontOut<'a> {
    pub(crate) out: Output,
    pub(crate) texts: Texts<'a>,
    pub(crate) host_owners: Vec<u8>,
    pub(crate) back: Option<FrontBack>,
}

/// Runs the entire front half in one long-lived coordinator call, fanning out
/// worker jobs across `host.executor.threads()` threads.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run<'a>(
    host: &'a Host<'a>,
    package: &str,
    packages: &Packages<'a>,
    goal: &Goal,
    metadata_only: bool,
    ins: &[PackageIn<'a>],
    sets: &[&'a dyn SourceSet],
    toolchain: Hash128,
    build_profile: BuildProfile,
    gates: &crate::opt::Gates,
) -> Result<FrontOut<'a>, DiagBuf> {
    let (threads, listed) = (host.executor.threads(), listing(ins));
    let keep = Arc::new(FrontKeep {
        stages: selfhost::Session::holding(threads),
        blobs: Blobs::default(),
        shared: SharedBoard::default(),
        parses: OnceLock::new(),
        index_entry: OnceLock::new(),
        index_job: IndexJob::default(),
    });
    let state = Arc::new(FrontState {
        host,
        toolchain,
        declaration_sources: packages.host_declaration_sources.clone(),
        session: packages.session,
        failed_inputs: packages.failed_inputs.to_vec(),
        keep,
        texts: OnceLock::new(),
        stage_stop: Mutex::default(),
        counters: Mutex::default(),
    });
    let looping = (threads > 1).then(|| selfhost::Session::holding(1));
    let start = encode_start(
        host,
        package,
        packages,
        goal,
        metadata_only,
        ins,
        sets,
        &listed,
        toolchain,
        build_profile,
        gates,
        if threads > 1 { threads } else { 0 },
    );
    let started = host.clock.now_ns();
    let answer = run_with_pool(&state, looping.as_ref(), sets, &listed, start, threads);
    state.count_task("UnitGraph", started);
    if let Some(l) = &looping {
        l.end();
    }

    let mut diags = DiagBuf::default();
    if let Some((stage, stop)) = lock(&state.stage_stop).take() {
        crate::diagnostics::report_stop(&mut diags, stage, &stop);
    }
    let answer = match answer {
        Ok(b) => b,
        Err(stop) => {
            if !diags.has_errors() {
                crate::diagnostics::report_stop(&mut diags, stop.stage, &stop);
            }
            return Err(diags);
        }
    };
    let mut front = decode_front_done(
        &state,
        packages,
        ins,
        toolchain,
        build_profile,
        gates.key,
        &answer,
    )
    .ok_or_else(|| {
        let mut d = DiagBuf::default();
        let bug = NotImplemented::bug(
            Stage::UnitGraph,
            "the front coordinator's result does not read",
        );
        crate::diagnostics::report_stop(&mut d, Stage::UnitGraph, &bug);
        d
    })?;
    if !diags.is_empty() {
        diags.append(&front.out.diags);
        front.out.diags = diags;
        if let Some(b) = &mut front.back {
            b.go_on = false;
        }
    }
    if state.stop_err() {
        if let Some(why) = front
            .texts
            .changed()
            .filter(|_| !host.std.has_read_errors())
        {
            front.out.diags.internal_error(NOWHERE, why);
        } else {
            crate::std_source_error(host.std, &mut front.out.diags);
        }
        if let Some(b) = &mut front.back {
            b.go_on = false;
        }
    }
    if front
        .back
        .as_ref()
        .is_some_and(|b| !b.go_on && b.tir_render.is_empty())
    {
        front.back = None;
    }
    Ok(front)
}

fn run_with_pool<'a, 's>(
    state: &'s Arc<FrontState<'a>>,
    looping: Option<&selfhost::Session>,
    sets: &[&'a dyn SourceSet],
    listed: &[Vec<SourceEntry>],
    start: Vec<u8>,
    threads: usize,
) -> Result<Vec<u8>, NotImplemented> {
    let run_coord = |board: &Board, parallel: bool| -> Result<Vec<u8>, NotImplemented> {
        let _span = hd_base::trace::span("phase", || "graph".to_owned());
        let mut inst = looping.unwrap_or(&state.keep.stages).hold()?;
        let (own, mut rest) = (RefCell::new(None::<JobCtx<'s>>), JobCtx::default());
        let co = CoordCtx {
            board,
            sets,
            listed,
            own: &own,
            parallel,
        };
        hd_cache::task(|| {
            inst.does(
                start,
                &mut |req| {
                    let mut cur = own.borrow_mut();
                    let job = cur.as_mut().unwrap_or(&mut rest);
                    let is_start = req.first() == Some(&33) || req.first() == Some(&36);
                    if is_start {
                        drop(cur);
                        return state.keep.serve(
                            state.host,
                            state.toolchain,
                            state.texts.get(),
                            Some(state),
                            Some(&co),
                            &mut rest,
                            req,
                            parallel,
                        );
                    }
                    state.keep.serve(
                        state.host,
                        state.toolchain,
                        state.texts.get(),
                        Some(state),
                        Some(&co),
                        job,
                        req,
                        parallel,
                    )
                },
                |why| failed(own.borrow().as_ref().map_or("graph", |j| &j.name), why),
            )
        })
    };
    #[cfg(feature = "threads")]
    if threads > 1 {
        let board = &Board::new(threads);
        let mut res = Err(failed("graph", "did not run"));
        std::thread::scope(|scope| {
            for w in 0..threads {
                let _ = std::thread::Builder::new()
                    .name(format!("hd-front-{w}"))
                    .stack_size(crate::sched::pool::WORKER_STACK)
                    .spawn_scoped(scope, move || worker_loop(state, board, w));
            }
            res = run_coord(board, true);
            lock(&board.boxes).closed = true;
            board.mail.iter().for_each(Condvar::notify_one);
        });
        if let Some(p) = lock(&board.boxes).panic.take() {
            std::panic::resume_unwind(p);
        }
        return res;
    }
    let _ = threads;
    run_coord(&Board::new(0), false)
}

#[cfg(feature = "threads")]
fn worker_loop(state: &FrontState<'_>, board: &Board, worker: usize) {
    let run = std::panic::AssertUnwindSafe(|| {
        let mut inst = None;
        while let Some((k, name, line)) = board.next(worker) {
            if inst.is_none() {
                match state.keep.stages.hold() {
                    Ok(h) => inst = Some(h),
                    Err(e) => {
                        lock(&state.stage_stop).get_or_insert((Stage::UnitGraph, e));
                        board.answer(k, None);
                        return;
                    }
                }
            }
            let ans = inst.as_mut().and_then(|held| {
                hd_cache::task(|| {
                    if line.starts_with(b"iface ") {
                        add(Counter::StageIfaces, 1);
                    }
                    let mut job = JobCtx {
                        _span: Some(hd_base::trace::span("task", || name.clone())),
                        started: state.host.clock.now_ns(),
                        name: name.clone(),
                        ..JobCtx::default()
                    };
                    let res = held.does(
                        line,
                        &mut |req| {
                            state.keep.serve(
                                state.host,
                                state.toolchain,
                                state.texts.get(),
                                Some(state),
                                None,
                                &mut job,
                                req,
                                true,
                            )
                        },
                        |why| failed(&name, why),
                    );
                    let res = match res {
                        Ok(b) => Some(b),
                        Err(e) => {
                            lock(&state.stage_stop).get_or_insert((kind_of(&name).1, e));
                            None
                        }
                    };
                    if let Some(bug) = job.failed.take() {
                        lock(&state.stage_stop).get_or_insert((bug.stage, bug));
                        return None;
                    }
                    if state.stop_err() {
                        return None;
                    }
                    state.count_task(kind_of(&job.name).0, job.started);
                    res
                })
            });
            board.answer(k, ans);
        }
    });
    if let Err(p) = std::panic::catch_unwind(run) {
        lock(&board.boxes).panic.get_or_insert(p);
        board.answer(0, None);
    }
}

fn skim_key(toolchain: Hash128, sources: &dyn SourceSet) -> Option<Hash128> {
    Some(hd_cache::depfiles_key(
        toolchain,
        &format!("src:{:032x}", sources.identity()?.0),
    ))
}

fn listing(packages: &[PackageIn<'_>]) -> Vec<Vec<SourceEntry>> {
    packages
        .iter()
        .map(|p| {
            p.sources
                .list()
                .into_iter()
                .filter(|e| p.scope == Scope::All || role_of(&e.path) == Role::Lib)
                .collect()
        })
        .collect()
}

fn write_packages(w: &mut Writer, packages: &[PackageIn<'_>], files: &[Vec<SourceEntry>]) {
    let reqs = |w: &mut Writer, list: &[(String, u16)]| {
        w.len_of(list);
        for (k, p) in list {
            w.str(k);
            w.u32(u32::from(*p));
        }
    };
    w.len_of(packages);
    for (p, fs) in packages.iter().zip(files) {
        w.str(p.name);
        w.str(p.identity);
        w.u8(u8::from(p.scope == Scope::Library));
        reqs(w, &p.requires);
        w_strs(w, &p.entries);
        reqs(w, &p.dev_requires);
        w.len_of(fs);
        for f in fs {
            w.str(&f.path);
        }
        for f in fs {
            w.hash(f.stamp);
        }
        w.u8(u8::from(p.sources.identity().is_some()));
        w.u8(u8::from(p.sources.partial()));
    }
}

fn bits(flags: &[(u32, bool)]) -> u32 {
    flags.iter().filter(|(_, on)| *on).map(|(f, _)| *f).sum()
}

#[allow(clippy::too_many_arguments)]
fn encode_start(
    host: &Host<'_>,
    package: &str,
    packages: &Packages<'_>,
    goal: &Goal,
    metadata_only: bool,
    ins: &[PackageIn<'_>],
    sets: &[&dyn SourceSet],
    listed: &[Vec<SourceEntry>],
    toolchain: Hash128,
    build_profile: BuildProfile,
    gates: &crate::opt::Gates,
    workers: usize,
) -> Vec<u8> {
    let report = cfg!(feature = "checked-report") && gates.checked && packages.report;
    let is_repl = matches!(goal, Goal::ReplInput { .. });
    let is_prog = matches!(
        goal,
        Goal::Program { .. }
            | Goal::ReplInput { .. }
            | Goal::Tests { .. }
            | Goal::Scenario { .. }
            | Goal::Fixture { .. }
            | Goal::Engine
    );
    let w_opt_strs = |w: &mut Writer, of: Option<&[String]>| {
        w.u8(u8::from(of.is_some()));
        if let Some(of) = of {
            w_strs(w, of);
        }
    };

    let mut open_w = Writer::default();
    write_packages(&mut open_w, ins, listed);
    let hosts: BTreeMap<usize, &HostPackage> = packages
        .host_packages
        .iter()
        .map(|h| (usize::from(h.package), h))
        .collect();
    for p in 0..ins.len() {
        let hp = hosts.get(&p);
        open_w.u8(u8::from(hp.is_some()));
        if let Some(hp) = hp {
            open_w.str(&hp.identity);
            w_opt(&mut open_w, hp.versioned_source.as_deref());
            open_w.str(&hp.manifest);
            open_w.u32(hp.declarations.as_ref().map_or(1, |t| t.line));
            open_w.len_of(hp.listed());
            for e in hp.listed() {
                open_w.str(&e.trait_path);
                open_w.u32(e.line);
                w_opt(&mut open_w, e.c.as_deref());
            }
        }
    }
    for on in [packages.single_file, gates.checked, report] {
        open_w.u8(u8::from(on));
    }
    w_opt_strs(&mut open_w, packages.profile.as_deref());
    open_w.u8(u8::from(is_repl));
    if let Goal::ReplInput { input } = goal {
        open_w.u32(*input);
        open_w.u32(packages.inputs_from.unwrap_or(*input));
        open_w.u8(u8::from(
            packages
                .query
                .as_ref()
                .is_some_and(|q| q.ask == Ask::Complete),
        ));
        w_u32s(&mut open_w, packages.failed_inputs);
        let text = (packages.session.is_some()
            && packages.inputs_from == Some(*input)
            && package != "std")
            .then(|| host.sources.text(&hd_project::repl_file(*input)))
            .flatten();
        w_opt(&mut open_w, text.as_deref());
    }

    let mut about_w = Writer::default();
    let v_tir = crate::verifies_tir(
        cfg!(debug_assertions),
        packages.checked,
        packages.verify_tir,
    );
    about_w.u32(bits(&[
        (2, metadata_only),
        (4, v_tir),
        (512, packages.lints),
        (1024, packages.wasm_target == hd_base::WasmTarget::Wasm64),
        (2048, build_profile == BuildProfile::Release),
    ]));
    let (gtag, gmods): (u8, &[String]) = match goal {
        Goal::Program { entry } | Goal::Scenario { entry, .. } => (0, std::slice::from_ref(entry)),
        Goal::Engine => (1, &[]),
        Goal::Fixture { modules } => (2, modules),
        Goal::Tests { .. } => (3, &[]),
        Goal::CheckTests => (4, &[]),
        Goal::Analyze => (5, &[]),
        Goal::ReplInput { .. } => (6, &[]),
    };
    about_w.u8(gtag);
    w_strs(&mut about_w, gmods);
    about_w.u8(u8::from(packages.body_fuel.is_some()));
    if let Some(steps) = packages.body_fuel {
        about_w.u64(steps);
    }
    w_opt_strs(&mut about_w, packages.check_roots.as_deref());
    let (asks, offset, qfile) = match &packages.query {
        None => (0, 0, None),
        Some(q) => (
            match q.ask {
                Ask::Complete => 1,
                Ask::Refers => 2,
                Ask::Uses => 3,
                Ask::Annotate => 4,
            },
            q.offset,
            Some(q.file.as_str()),
        ),
    };
    about_w.u8(asks);
    about_w.u32(offset);
    w_opt(&mut about_w, qfile);
    let render = if crate::tir_view::PRINTS {
        host.render_tir
    } else {
        &[]
    };
    about_w.len_of(render);
    for pat in render {
        about_w.str(pat);
    }
    about_w.hash(toolchain);
    about_w.hash(packages.wasm_features().key(gates.key));
    let chunks = packages.test_chunks.filter(|_| {
        matches!(goal, Goal::Tests { .. })
            && !packages.instruction_origins
            && packages.session.is_none()
            && host.render_tir.is_empty()
    });
    about_w.str(&format!(
        "{goal:?} {build_profile:?} {chunks:?} {} {report}",
        gates.checked
    ));
    let fetched: Vec<bool> = std::iter::once(false)
        .chain(packages.deps.iter().map(|d| d.fetched))
        .chain(std::iter::once(false))
        .collect();
    for p in 0..ins.len() {
        let id = sets[p].identity().unwrap_or_else(|| {
            let mut h = hd_base::StableHasher::new("unnamed-source-set");
            h.str(ins[p].identity);
            h.finish()
        });
        about_w.u8(u8::from(fetched[p]));
        about_w.u8(u8::from(is_repl || sets[p].partial()));
        about_w.hash(id);
    }
    about_w.u32(0);

    let run_flags = bits(&[
        (1, metadata_only),
        (
            2,
            packages.check_output == CheckOutput::DiagnosticsAndPositions || is_prog,
        ),
        (4, packages.doc_scopes),
        (8, packages.c_tables),
        (16, packages.session.is_some()),
        (32, packages.grants.is_some()),
        (64, packages.query.is_some()),
        (128, is_prog),
        (256, matches!(goal, Goal::Tests { .. })),
        (512, packages.host_packages.iter().any(HostPackage::lists)),
        (1024, crate::tir_view::PRINTS && !host.render_tir.is_empty()),
        (2048, is_repl),
    ]);
    let (order, seed) = match host.executor {
        Executor::Serial(crate::sched::SerialOrder::Fifo) => (0u8, 0u64),
        Executor::Serial(crate::sched::SerialOrder::Shuffled(s)) => (2u8, s),
        _ => (1u8, 0u64),
    };
    let mut w = Writer::default();
    w.bytes.extend_from_slice(b"graph run\n");
    w.blob(&open_w.bytes);
    w.blob(&about_w.bytes);
    w.u32(run_flags);
    w.u32(u32_of(workers));
    w.u8(order);
    if order == 2 {
        w.u64(seed);
    }
    if let Goal::Tests { module, filter } = goal {
        w_opt(&mut w, module.as_deref());
        w_opt(&mut w, filter.as_deref());
    }
    if let Some(grants) = &packages.grants {
        for keys in grants {
            w_strs(&mut w, keys);
        }
    }
    if let Goal::ReplInput { input } = goal {
        w.u32(packages.inputs_from.unwrap_or(*input));
        w.u32(*input);
        w_u32s(&mut w, packages.failed_inputs);
    }
    w.bytes
}

#[allow(clippy::too_many_arguments)]
fn decode_front_done<'a>(
    state: &FrontState<'a>,
    packages: &Packages<'_>,
    ins: &[PackageIn<'a>],
    toolchain: Hash128,
    profile: BuildProfile,
    pipeline: Hash128,
    bytes: &[u8],
) -> Option<FrontOut<'a>> {
    let keep = &state.keep;
    let mut r = Reader::new(bytes);
    let (_stopped, mut go_on, need_pos, depfiles_hit) =
        (r.u8() != 0, r.u8() != 0, r.u8() != 0, r.u8());
    let decided = Decided {
        package: r.hash(),
        settings: r.hash(),
    };
    let (build_id, program_key) = (r.u64(), (r.u8() != 0).then(|| r.hash()));
    let bug = r_opt(&mut r);
    let unsup: Vec<_> = (0..r.count())
        .map(|_| (r.u32() as usize, r.u32(), r.u32(), r.str().to_owned()))
        .collect();
    let poison = r.str().to_owned();
    let mut out = Output {
        diags: DiagBuf::read(&mut r),
        analysis_diags: DiagBuf::read(&mut r),
        profile,
        target: packages.target,
        features: packages.features,
        level: packages.level,
        checked: packages.checked,
        toolchain,
        pipeline,
        ..Output::default()
    };
    if let Some(what) = bug {
        crate::diagnostics::report_stop(
            &mut out.diags,
            Stage::UnitIface,
            &NotImplemented::bug(Stage::UnitIface, what),
        );
        go_on = false;
    }
    for (m, lo, hi, what) in unsup {
        let stop = NotImplemented::new(Stage::Body, what).at(Span {
            file: FileId::from_raw(u32_of(m)),
            lo,
            hi,
        });
        crate::diagnostics::report_stop(&mut out.diags, Stage::Body, &stop);
        go_on = false;
    }
    if !poison.is_empty() {
        let stop = NotImplemented::bug(
            Stage::ModuleFinish,
            format!("TIR verifier: invariant 3: poison in `{poison}`, in a program without errors"),
        );
        crate::diagnostics::report_stop(&mut out.diags, Stage::ModuleFinish, &stop);
        go_on = false;
    }

    let mut table = ModuleTable {
        packages: ins.iter().map(|p| p.name.to_owned()).collect(),
        roots: r_strs(&mut r),
        ..ModuleTable::default()
    };
    let n_mods = r.count();
    let (mut mod_flags, mut test_uses, mut deps) =
        (Vec::with_capacity(n_mods), Vec::new(), Vec::new());
    for m in 0..n_mods {
        let id = ModuleId::from_raw(u32_of(m));
        table.files.push(r.str().to_owned());
        let (path, package, unit) = (
            r.str().to_owned(),
            u16::try_from(r.u32()).ok()?,
            UnitId::from_raw(r.u32()),
        );
        out.source_hashes.push(Some(r.hash()));
        mod_flags.push(r.u8());
        out.uses
            .push(r_u32s(&mut r).into_iter().map(|x| x as usize).collect());
        if go_on {
            test_uses.push(r_u32s(&mut r).into_iter().map(ModuleId::from_raw).collect());
            deps.push(r_u32s(&mut r).into_iter().map(ModuleId::from_raw).collect());
        }
        if need_pos {
            out.printed.push(r.str().to_owned());
            out.code_lines.push(Arc::from(r.blob()));
        }
        table.by_path.entry(path.clone()).or_insert(id);
        table.modules.push(Module {
            id,
            file: FileId::from_raw(id.raw()),
            package,
            path,
            unit,
        });
    }
    let n_units = r.count();
    for u in 0..n_units {
        table.units.push(Unit {
            id: UnitId::from_raw(u32_of(u)),
            path: r.str().to_owned(),
            package: u16::try_from(r.u32()).ok()?,
            modules: Vec::new(),
        });
    }
    for m in &table.modules {
        table.units.get_mut(m.unit.idx())?.modules.push(m.id);
    }
    for _ in 0..r.count() {
        table.shown_roots.push(ShownRoot {
            root: r.str().to_owned(),
            ident: r.str().to_owned(),
            key: r_opt(&mut r),
        });
    }

    let iface: Vec<Option<HeldIface>> = (0..r.count())
        .map(|_| {
            (r.u8() != 0).then(|| {
                let (deep, loose) = (r.hash(), r.u8() != 0);
                let sections = (0..8).map(|_| keep.blobs.get(r.u32())).collect();
                let bid = r.u32();
                let broken = if bid == 0 {
                    NO_ROWS.to_vec()
                } else {
                    keep.blobs.get(bid).to_vec()
                };
                HeldIface {
                    sections,
                    broken,
                    deep,
                    loose,
                }
            })
        })
        .collect();
    let check: Vec<Option<CheckOut>> = (0..r.count())
        .map(|_| {
            (r.u8() != 0).then(|| {
                let (whole, found) = (r.u8() != 0, r.u8());
                let sections: Entry = r_u32s(&mut r)
                    .into_iter()
                    .map(|id| keep.blobs.get(id))
                    .collect::<Vec<_>>()
                    .into();
                CheckOut {
                    sections,
                    whole,
                    found,
                }
            })
        })
        .collect();

    let mut init_runs = vec![Vec::new(); n_units];
    for _ in 0..r.count() {
        let u = r.u32() as usize;
        init_runs[u] = decode_runs(r.blob())?;
    }

    let repl_sorted = (0..r.count())
        .map(|_| (r.u32(), r.u32() as usize, r.u8() != 0))
        .collect();
    let leaves_blob = r.blob();
    let built_map: BTreeMap<_, _> = (0..r.count())
        .map(|_| {
            let (n, u, hb, m) = (r.u32(), r.u32(), r.u32(), r.u32());
            (
                n,
                (
                    (u != u32::MAX).then_some(u as usize),
                    hb,
                    (m != u32::MAX).then_some(m as usize),
                ),
            )
        })
        .collect();
    let leaves = (!leaves_blob.is_empty())
        .then(|| Session::decode_leaves(leaves_blob, &built_map, &iface, &check, &keep.blobs))
        .flatten();

    let ug = r.blob();
    if !ug.is_empty() {
        out.ungranted = decode_diags(ug).unwrap_or_default();
    }
    out.case_needs = (0..r.count())
        .map(|_| {
            let m = r.u32() as usize;
            (
                table.files.get(m).cloned().unwrap_or_default(),
                r_strs(&mut r),
            )
        })
        .collect();
    let host_owners = r.blob().to_vec();
    out.editor = (r.u8() != 0).then(|| r.blob().to_vec());
    out.doc_pages = r_strs(&mut r);
    out.scopes = (0..r.count())
        .map(|_| (r.str().to_owned(), r.blob().to_vec()))
        .collect();
    let tp = r.blob();
    let test_plan = if tp.is_empty() {
        Vec::new()
    } else {
        decode_test_plan(tp, &table)?
    };
    let tir_render: Vec<_> = (0..r.count())
        .map(|_| {
            (
                r.u32() as usize,
                keep.blobs.get(r.u32()),
                keep.blobs.get(r.u32()),
                keep.blobs.get(r.u32()),
            )
        })
        .collect();

    let mut counters = *std::mem::take(&mut *lock(&state.counters));
    (
        counters.modules_checked,
        counters.ifaces_built,
        counters.parsed,
    ) = (r_strs(&mut r), r_strs(&mut r), r_strs(&mut r));
    for _ in 0..r.count() {
        counters.check_keys.insert(r.str().to_owned(), r.hash());
    }
    for _ in 0..r.count() {
        counters.deep_hashes.insert(r.str().to_owned(), r.hash());
    }
    for (stage, n) in [
        (Stage::HeaderCheck, r.u32()),
        (Stage::InitOrder, r.u32()),
        (Stage::Coherence, r.u32()),
    ] {
        if n > 0 {
            *counters.parts_computed.entry(stage.name()).or_default() += n as usize;
        }
    }
    if depfiles_hit != 0 {
        let k = EntryKind::Depfiles.as_str();
        *if depfiles_hit == 2 {
            counters.hits.entry(k)
        } else {
            counters.misses.entry(k)
        }
        .or_default() += 1;
    }
    if !(r.ok() && r.at_end()) {
        return None;
    }
    out.counters = counters;

    let texts = state.texts.get().cloned().unwrap_or_default();
    let back = if go_on || !tir_render.is_empty() {
        Some(FrontBack {
            keep: Arc::clone(keep),
            go_on,
            decided,
            build_id,
            program_key,
            table,
            mod_flags,
            test_uses,
            deps,
            iface,
            check,
            init_runs,
            repl_sorted,
            host_owners: host_owners.clone(),
            test_plan,
            tir_render,
            leaves,
        })
    } else {
        out.counters.sort();
        out.counters.trace();
        if out.diags.has_errors() {
            out.analysis_diags = DiagBuf::default();
        }
        if packages.c_tables {
            out.c_tables.clone_from(&host_owners);
        }
        out.tests = test_plan.into_iter().map(|p| p.case).collect();
        out.ifaces = table
            .units
            .iter()
            .filter_map(|u| {
                Some((
                    u.path.clone(),
                    iface[u.id.idx()].as_ref()?.sections[0].clone(),
                ))
            })
            .collect();
        out.checks = check
            .into_iter()
            .map(|c| c.filter(|c| c.whole).map(|c| c.sections))
            .collect();
        out.files = table.files;
        out.modules = table.modules.into_iter().map(|m| m.path).collect();
        out.shown_roots = table.shown_roots;
        None
    };
    Some(FrontOut {
        out,
        texts,
        host_owners,
        back,
    })
}

fn decode_test_plan(bytes: &[u8], table: &ModuleTable) -> Option<Vec<Planned>> {
    let mut r = Reader::new(bytes);
    let out = (0..r.count())
        .map(|_| {
            let (module, line) = (r.u32() as usize, r.u32());
            let (name, kind, item) = (r.str().to_owned(), r.str().to_owned(), r.str().to_owned());
            let (ignore, expect_panic) = (r_opt(&mut r), r_opt(&mut r));
            let (run, chunk) = ((r.u8() == 1).then(|| (r.u32(), r.u32())), r.u32());
            Planned {
                module,
                item,
                case: TestCase {
                    module: table.modules.get(module).map_or_default(|m| m.path.clone()),
                    file: table.files.get(module).cloned().unwrap_or_default(),
                    line,
                    name,
                    kind,
                    ignore,
                    expect_panic,
                    run,
                    chunk,
                },
            }
        })
        .collect();
    (r.ok() && r.at_end()).then_some(out)
}

/// Renumbers running test cases across chunks after `split_tests`.
pub(crate) fn rechunk(plan: &[Planned], counts: &[u32]) -> Vec<Planned> {
    let (mut prog, mut left, mut mods, mut next) = (
        0usize,
        counts.first().copied().unwrap_or(u32::MAX),
        BTreeMap::new(),
        0u32,
    );
    plan.iter()
        .cloned()
        .map(|mut p| {
            if p.case.ignore.is_none() {
                if left == 0 {
                    prog += 1;
                    left = counts.get(prog).copied().unwrap_or(u32::MAX);
                    mods.clear();
                    next = 0;
                }
                left -= 1;
                let fresh = u32_of(mods.len());
                p.case.run = Some((next, *mods.entry(p.module).or_insert(fresh)));
                next += 1;
            }
            p.case.chunk = u32_of(prog);
            p
        })
        .collect()
}

pub(crate) fn decode_runs(b: &[u8]) -> Option<Vec<Vec<InitRun>>> {
    let mut r = Reader::new(b);
    let cycles = (0..r.count())
        .map(|_| {
            (0..r.count())
                .map(|_| {
                    let (module, start, _end) = (r.str().to_owned(), r.u32(), r.u32());
                    InitRun {
                        module,
                        start,
                        insts: r.u32()..r.u32(),
                    }
                })
                .collect()
        })
        .collect();
    r.ok().then_some(cycles)
}

pub(crate) fn body_index(
    section: &CacheSection,
    profile: BuildProfile,
) -> Option<Vec<(Hash128, Range<usize>)>> {
    let (mut r, mut out) = (Reader::new(section), Vec::new());
    for _ in 0..r.count() {
        let (item, of, bytes) = (r.hash(), r.u8(), r.blob());
        let end = section.range.start + r.pos();
        if runs_in(of, profile) {
            out.push((item, end - bytes.len()..end));
        }
    }
    r.ok().then_some(out)
}

pub(crate) const fn runs_in(of: u8, profile: BuildProfile) -> bool {
    of == 0
        || of
            == match profile {
                BuildProfile::Checked => 2,
                BuildProfile::Release => 4,
            }
}

impl Run<'_> {
    pub(crate) fn held(&self, f: UnitId) -> Option<&HeldIface> {
        self.iface.get(f.idx())?.as_ref()
    }
    pub(crate) fn check_part(&self, m: usize, n: usize) -> &[u8] {
        self.check
            .get(m)
            .and_then(Option::as_ref)
            .and_then(|c| c.sections.get(n))
            .map_or(&[], |s| s)
    }
    pub(crate) fn builds_module(&self, m: usize) -> bool {
        self.front.mod_flags.get(m).is_some_and(|f| f & 2 != 0)
    }
    pub(crate) fn is_kept(&self, m: usize) -> bool {
        self.front.mod_flags.get(m).is_some_and(|f| f & 4 != 0)
    }
    pub(crate) fn public_main(&self, m: usize) -> bool {
        self.front.mod_flags.get(m).is_some_and(|f| f & 1 != 0)
    }
    pub(crate) fn host_owners(&self) -> &[u8] {
        &self.front.host_owners
    }
    pub(crate) fn test_plan(&self) -> Vec<Planned> {
        let counts = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
        if counts.is_empty() {
            self.front.test_plan.clone()
        } else {
            rechunk(&self.front.test_plan, counts)
        }
    }
    pub(crate) fn leaves(&self, linked: crate::wasm::Session) -> Option<Session> {
        let mut s = self.front.leaves.clone()?;
        s.linked = Some(linked);
        Some(s)
    }
    pub(crate) fn fixture_modules(&self) -> &HashSet<String> {
        self.fixture_modules.get_or_init(|| {
            let Goal::Fixture { modules } = &self.goal else {
                return HashSet::default();
            };
            let pkg = hd_project::package_ident(&self.package);
            modules.iter().map(|m| format!("{pkg}.{m}")).collect()
        })
    }
    pub(crate) fn template_plans(&self, m: usize) -> Plans {
        let module = &self.table.modules[m];
        let job = format!("goal plans {} 0 {m}", module.unit.idx()).into_bytes();
        let given = self
            .front
            .keep
            .post_job(self.host, self.toolchain, &self.texts, |i, s| {
                i.plans(&self.paths, &module.path, job, s)
            });
        self.stage(Stage::Body, given)
            .map_or_default(|p| p.into_iter().collect())
    }
    pub(crate) fn declaration(&self, def: DefId) -> Option<Span> {
        let (mut tables, mut head, mut slot) = (self.blank(), Writer::default(), Writer::default());
        let row = tables.def(def);
        tables.write(&mut head);
        slot.u32(0);
        slot.blob(&head.bytes);
        slot.u32(row);
        self.place(6, 0, &slot.bytes)
    }
    pub(crate) fn node(&self, m: usize, node: NodeIdx) -> Option<Span> {
        self.place(7, m, &node.raw().to_le_bytes())
    }
    fn place(&self, what: u8, at: usize, bytes: &[u8]) -> Option<Span> {
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"report\n");
        job.u32(1);
        job.u8(what);
        job.u32(u32_of(at));
        job.blob(bytes);
        let ans = self
            .front
            .keep
            .post_job(self.host, self.toolchain, &self.texts, |i, s| {
                i.does(job.bytes, s, |why| {
                    NotImplemented::bug(
                        Stage::PackageResult,
                        format!("the front stage failed on the job `report`: {why}"),
                    )
                })
            });
        let ans = self.stage(Stage::PackageResult, ans)?;
        let mut r = Reader::new(&ans);
        let placed = DiagBuf::read(&mut r);
        let ok = if r.ok() && r.at_end() {
            Ok(())
        } else {
            Err(NotImplemented::bug(
                Stage::PackageResult,
                "the placed rows do not read",
            ))
        };
        self.stage(Stage::PackageResult, ok)?;
        placed.rows().next().map(|row| row.primary)
    }
    pub(crate) fn count_task(&self, kind: &'static str, started: u64) {
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind).or_default() += 1;
        *c.stage_ns.entry(kind).or_default() += self.host.clock.now_ns().saturating_sub(started);
    }
}

impl crate::Env<'_> {
    pub(crate) fn build_id(&self) -> u64 {
        self.run.front.build_id
    }
}

/// Thin wrapper for `lex`-stage tool queries (`source_flags`, `test_programs`).
pub(crate) struct Tool<'a> {
    pub package: &'a str,
    pub sources: &'a dyn SourceSet,
    pub store: &'a dyn CacheStore,
    pub toolchain: Hash128,
}

impl Tool<'_> {
    fn answer<T>(
        &self,
        what: u8,
        rest: &[u8],
        read: impl FnOnce(&mut Reader<'_>, &[SourceEntry]) -> Option<T>,
    ) -> Result<T, String> {
        let alone = [PackageIn {
            name: self.package,
            identity: self.package,
            sources: self.sources,
            scope: Scope::All,
            requires: Vec::new(),
            entries: Vec::new(),
            dev_requires: Vec::new(),
        }];
        let (files, key) = (listing(&alone), skim_key(self.toolchain, self.sources));
        let mut job = Writer::default();
        job.u8(what);
        write_packages(&mut job, &alone, &files);
        job.bytes.extend_from_slice(rest);
        let ans = hd_base::syntax::modules(&job.bytes, &mut |asked| {
            let asked = String::from_utf8_lossy(asked);
            match asked.split_once(' ').unwrap_or((&asked, "")) {
                ("skims", _) => key
                    .and_then(|k| CachePlace::new(self.toolchain, k, false).read(self.store))
                    .unwrap_or_default(),
                (_, of) => of
                    .parse()
                    .ok()
                    .and_then(|k: usize| self.sources.read(&files[0].get(k)?.path))
                    .map_or_default(|b| String::from_utf8_lossy(&b).into_owned().into_bytes()),
            }
        })?;
        let mut r = Reader::new(&ans);
        let found = read(&mut r, &files[0]);
        let rows: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
        let found = found
            .filter(|_| r.ok() && r.at_end())
            .ok_or_else(|| "the package of a run does not read".to_owned())?;
        if let Some(key) = key {
            for rows in rows {
                CachePlace::new(self.toolchain, key, false).write(self.store, rows);
            }
        }
        Ok(found)
    }
    pub(crate) fn flags(&self) -> Result<Vec<SourceFlags>, String> {
        self.answer(b'f', &[], |r, files| {
            (0..r.count())
                .map(|_| {
                    Some(SourceFlags {
                        path: files.get(r.u32() as usize)?.path.clone(),
                        tests_block: r.u8() != 0,
                        fences: r.u8() != 0,
                        doc_includes: r.u8() != 0,
                    })
                })
                .collect()
        })
    }
    pub(crate) fn test_programs(&self, wanted: &Writer) -> Result<Vec<TestProgram>, String> {
        self.answer(b'e', &wanted.bytes, |r, files| {
            let name = |at: u32| Some(files.get(at as usize)?.path.clone());
            (0..r.count())
                .map(|_| {
                    let (own, keep, named, module) =
                        (r.u32(), r_u32s(r), r.u8() == 1, r.str().to_owned());
                    Some(TestProgram {
                        file: if own == u32::MAX {
                            None
                        } else {
                            Some(name(own)?)
                        },
                        keep: keep.into_iter().map(name).collect::<Option<_>>()?,
                        module: named.then_some(module),
                        here: r.u8() == 1,
                    })
                })
                .collect()
        })
    }
}
