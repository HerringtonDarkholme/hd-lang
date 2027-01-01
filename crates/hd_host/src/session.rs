//! A REPL session on `native` (spec `cli.repl.*`; `docs/compiler/live-execution.md`
//! §4 and §5).
//!
//! A linked session retains initialized code epochs in one Store. Its
//! first module owns the memories, table and allocator; later modules
//! import the earlier epochs and run only their new input. Code that no
//! later input can call is reclaimed by replacing the Store when its bytes
//! reach the live state. Sparse memory images and numeric host globals
//! preserve bindings from reclaimed epochs; callable code keeps its epoch.
//! A completed input also checkpoints when its active journal exceeds its
//! threshold. Restore reconstructs retained code over the original provider,
//! restores that image and replays only the active tail.
//!
//! Historical reload compiles a fresh linked base containing the kept
//! source prefix, replays its recorded effects once without live calls,
//! and adopts the initialized instance for the next extension.
//!
//! - An input that was stopped or cancelled is skipped and reported
//!   (`cli.repl.rebuild.stopped`): it ended partway, so running it again
//!   could not repeat it.
//! - The first input whose text is not the one it ran, or that asks the
//!   host for what its record does not hold, or ends otherwise, is
//!   dropped with every later input, and reported
//!   (`cli.repl.rebuild.prefix`). One that ran before it diverged may have
//!   changed earlier values, so the session then replays the kept inputs
//!   once more in a new store. The new input then runs only when every
//!   dropped input is one the caller left out of the program, as a
//!   rebuild that no longer builds it does.
//! - After an input that did not end with status 0, the session drops the
//!   host operations it left pending and calls `hd.reset`, which clears
//!   the runtime state a trap leaves set, so the next input starts as the
//!   first did (`cli.repl.panic`). What it changed in earlier inputs'
//!   values stays (`cli.repl.panic.mutations`).
//!
//! A `Stopper` interrupts the input that runs. While Wasm runs, the input
//! traps at the next epoch tick or host call and is `stopped`
//! (`cli.repl.stop`). While it waits on the host, the wait wakes at once
//! and the session calls `hd.cancel`, which cancels its root suspension by
//! `req.cancel.steps`: its `defer` suites run and it is `cancelled`
//! (`cli.repl.cancel`). Either way it then ends as a panicking input does.
//!
//! The journal threshold bounds the active tail in linked sessions;
//! archived host results remain available for historical reload.

use hd_base::{Hash128, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use hd_engine::Linker;
use hd_run::journal::{
    End, InputMeta, Recorder, Replay, SESSION_CAP, SharedStage, join_chunks, load_record,
};
use hd_run::{HostSetup, Instance, RunEnd, StartError};

use crate::cache;
use crate::engine::{EngineConfig, NativeEngine, new_store};
use crate::host::{Host, HostIo, define_session, supported, unsupported_message};
use crate::instance::NativeInstance;
use crate::profiles::RuntimeProfile;
use crate::runtime::reactor::Waker;

/// Private compiler/host ABI, absent from ordinary programs.
///
/// Version `1` uses 32-bit Wasm linear addresses (`ptr_bytes = 4`).
/// Version `2` uses 64-bit native pointers (`ptr_bytes = 8`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub epoch: u32,
    pub data_bytes: u32,
    pub table_len: u32,
    /// Pointer width in bytes: `4` for v1 (32-bit Wasm), `8` for v2 (64-bit native).
    pub ptr_bytes: u8,
    pub relocations: Vec<u32>,
}

/// Compile-time base offset subtracted when relocating session data pointers.
pub const SESSION_DATA_BASE: u64 = 16;

fn leb(bytes: &[u8], at: &mut usize) -> Result<usize, String> {
    hd_base::leb::get(bytes, at, 32)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| "truncated session metadata, or a length over u32".into())
}

impl SessionInfo {
    /// Decodes a raw `hd.session` manifest payload (version 1 or version 2).
    ///
    /// Cost: O(relocations.len()).
    pub fn decode(data: &[u8]) -> Result<Self, String> {
        if data.len() < 20 || !data.len().is_multiple_of(4) {
            return Err("truncated session manifest".into());
        }
        let words: Vec<_> = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let ptr_bytes: u8 = match words[0] {
            1 => 4,
            2 => 8,
            _ => return Err("unsupported session manifest".into()),
        };
        if words[4] as usize != words.len() - 5 {
            return Err("unsupported session manifest".into());
        }
        let width = u32::from(ptr_bytes);
        if words[5..]
            .iter()
            .any(|offset| offset.checked_add(width).is_none_or(|end| end > words[2]))
        {
            return Err("session relocation is outside its static segment".into());
        }
        Ok(Self {
            epoch: words[1],
            data_bytes: words[2],
            table_len: words[3],
            ptr_bytes,
            relocations: words[5..].to_vec(),
        })
    }

    /// Reads the `hd.session` custom section from a Wasm module (version 1 or 2).
    pub fn read(wasm: &[u8]) -> Result<Option<Self>, String> {
        if wasm.get(..8) != Some(b"\0asm\x01\0\0\0") {
            return Err("not a Wasm module".into());
        }
        let mut at = 8;
        let mut info = None;
        while at < wasm.len() {
            let kind = wasm[at];
            at += 1;
            let length = leb(wasm, &mut at)?;
            let end = at.checked_add(length).ok_or("session section overflow")?;
            let body = wasm.get(at..end).ok_or("truncated Wasm section")?;
            at = end;
            if kind != 0 {
                continue;
            }
            let mut start = 0;
            let length = leb(body, &mut start)?;
            let end = start.checked_add(length).ok_or("session name overflow")?;
            if body.get(start..end) != Some(b"hd.session") {
                continue;
            }
            if info.is_some() {
                return Err("duplicate session manifests".into());
            }
            info = Some(Self::decode(&body[end..])?);
        }
        Ok(info)
    }

    /// Whether this manifest uses 64-bit native pointers (version 2).
    #[must_use]
    pub fn is_native(&self) -> bool {
        self.ptr_bytes == 8
    }
}

/// Applies 64-bit pointer relocations in `segment` for a v2 (`ptr_bytes == 8`)
/// session module placed at runtime address `data` from compile-time base
/// `base_offset` (typically [`SESSION_DATA_BASE`]).
///
/// For each offset in `relocations`, reads `u64::from_le_bytes`, computes
/// `word.wrapping_add(data).wrapping_sub(base_offset)`, and writes back 8 bytes.
///
/// Cost: O(relocations.len()), zero allocations.
pub fn relocate_64(
    segment: &mut [u8],
    data: u64,
    base_offset: u64,
    relocations: &[u32],
) -> Result<(), String> {
    for &offset in relocations {
        let start = usize::try_from(offset).map_err(|_| "session relocation overflow")?;
        let end = start.checked_add(8).ok_or("session relocation overflow")?;
        let slot = segment
            .get_mut(start..end)
            .ok_or("session relocation is outside its static segment")?;
        let mut word = [0u8; 8];
        word.copy_from_slice(slot);
        let value = u64::from_le_bytes(word)
            .wrapping_add(data)
            .wrapping_sub(base_offset);
        slot.copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

/// Applies 64-bit pointer relocations directly at process address `data`
/// spanning `data_bytes` bytes.
///
/// # Safety
/// `data..data + data_bytes` must be a live, writable guest static segment.
#[allow(unsafe_code)]
unsafe fn relocate_64_raw(
    data: u64,
    data_bytes: usize,
    base_offset: u64,
    relocations: &[u32],
) -> Result<(), String> {
    if relocations.is_empty() {
        return Ok(());
    }
    let ptr = usize::try_from(data).map_err(|_| "session relocation address overflow")?;
    if ptr == 0 || ptr.checked_add(data_bytes).is_none() || isize::try_from(data_bytes).is_err() {
        return Err("session relocation segment address is invalid".into());
    }
    // SAFETY: caller guarantees `ptr..ptr + data_bytes` is a live writable
    // guest segment, and bounds/non-null were checked above.
    let segment = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, data_bytes) };
    relocate_64(segment, data, base_offset, relocations)
}

struct LinkedModule {
    module: Arc<hd_engine::Module>,
    /// The hash of its Wasm bytes, which its journal rows name
    /// (`Recorder::input`): the compiled `module` is all that runs, so
    /// the session keeps no copy of the bytes.
    code: Hash128,
    info: SessionInfo,
    number: u32,
    source: String,
    data: u64,
    keeps_code: bool,
}

fn module_code_bytes(module: &hd_engine::Module) -> usize {
    let image = module.image_range();
    image.end.addr().saturating_sub(image.start.addr())
}

/// A sparse linear-memory image. Four KiB is a storage granule, not a
/// memory limit; zero blocks need no allocation in the checkpoint.
struct MemoryImage {
    name: &'static str,
    len: usize,
    pages: Vec<(usize, Vec<u8>)>,
}

impl MemoryImage {
    const GRANULE: usize = 4096;

    fn nonzero(bytes: &[u8]) -> bool {
        bytes != &[0; Self::GRANULE][..bytes.len()]
    }

    fn capture(name: &'static str, bytes: &[u8]) -> Self {
        // cost: inspect the memory once, copying only nonzero granules.
        let pages = bytes
            .chunks(Self::GRANULE)
            .enumerate()
            .filter(|(_, bytes)| Self::nonzero(bytes))
            .map(|(page, bytes)| (page * Self::GRANULE, bytes.to_vec()))
            .collect();
        Self {
            name,
            len: bytes.len(),
            pages,
        }
    }

    fn clear_initial_data(bytes: &mut [u8]) {
        // cost: scan the fresh memory once, clearing initialized granules
        // only. Writing the whole zero reservation would commit its pages.
        for page in bytes.chunks_mut(Self::GRANULE) {
            if Self::nonzero(page) {
                page.fill(0);
            }
        }
    }

    #[cfg(feature = "testing")]
    fn stored_bytes(&self) -> usize {
        self.pages.iter().map(|(_, bytes)| bytes.len()).sum()
    }
}

struct SavedGlobal {
    epoch: u32,
    name: String,
    ty: hd_engine::GlobalType,
    value: hd_engine::Val,
}

struct Checkpoint {
    memories: Vec<MemoryImage>,
    globals: Vec<SavedGlobal>,
    epochs: u32,
    table_len: u64,
}

struct Linked {
    instances: HashMap<u32, hd_engine::Instance>,
    modules: Vec<LinkedModule>,
    /// Globals from epochs whose code has been reclaimed. Handles belong
    /// to the current Store and are recreated from a checkpoint on restore.
    globals: HashMap<(u32, String), hd_engine::Global>,
    epochs: u32,
    last_code: Option<Hash128>,
    table_len: u32,
    live_code_bytes: usize,
    dead_code_bytes: usize,
    #[cfg(feature = "testing")]
    compactions: u64,
    /// Completed source inputs, including every input in a rebuilt base.
    sources: Vec<(u32, String)>,
    checkpoint: Option<Checkpoint>,
    archives: Vec<Vec<u8>>,
    history: OnceLock<Vec<u8>>,
    execution: u128,
    cap: usize,
    cancelled: Option<u32>,
    /// Retains recoverable evidence if a restore fails after replacing the
    /// Store. Its old instance handles must never be used in the new Store.
    restore_failed: Option<Vec<u8>>,
    /// Whether this linked session uses native 64-bit OS pointers (v2 manifest
    /// or `VmCtx`-backed modules) and therefore rolls back via pure journal
    /// replay with zero linear-memory `MemoryImage` snapshots.
    native: bool,
}

impl Linked {
    fn new(cap: usize, execution: u128, native: bool) -> Self {
        Self {
            instances: HashMap::default(),
            modules: Vec::new(),
            globals: HashMap::default(),
            epochs: 0,
            last_code: None,
            table_len: 0,
            live_code_bytes: 0,
            dead_code_bytes: 0,
            #[cfg(feature = "testing")]
            compactions: 0,
            sources: Vec::new(),
            checkpoint: None,
            archives: Vec::new(),
            history: OnceLock::new(),
            execution,
            cap,
            cancelled: None,
            restore_failed: None,
            native,
        }
    }
}

const MEMORIES: [&str; 2] = ["hd.x", "hd.session.heap"];

fn session_import(module: &str) -> bool {
    module == "hd:session" || module.starts_with("hd:session:")
}

fn source_index<'a>(sources: &[(u32, &'a str)]) -> HashMap<u32, &'a str> {
    let mut index = HashMap::default();
    // cost: index the caller's complete source prefix once, preserving the
    // first occurrence as the former find() did; no scan per kept input.
    for &(number, text) in sources {
        index.entry(number).or_insert(text);
    }
    index
}

/// A REPL session: its host and its journal. Like the `Engine` methods,
/// it runs on a thread with at least `thread_stack` of stack.
pub struct NativeSession {
    /// The store, and the input that runs or ran last.
    run: NativeInstance,
    /// The host imports of the module that runs.
    linker: Linker<Host>,
    /// The host imports `linker` defines, as (module, name).
    hosts: HashSet<(String, String)>,
    config: EngineConfig,
    profile: RuntimeProfile,
    /// Set by a `Stopper`; the store's epoch callback, every host call and
    /// the host's wait read it.
    flag: Arc<AtomicBool>,
    /// The hd stage backing this session's journal and replay.
    journal_backend: SharedStage,
    linked: Option<Linked>,
}

/// Retained execution state, for resource-bound regression tests.
#[cfg(feature = "testing")]
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionRetention {
    /// Instances held in the current Store.
    pub instances: usize,
    /// Modules held by the session, excluding the engine's bounded cache.
    pub modules: usize,
    /// Modules whose exported code or table entries remain callable.
    pub kept_modules: usize,
    /// Extensions also held outside this linked session.
    pub shared_extensions: usize,
    /// The live-state byte budget that pays for a Store rebuild.
    pub live_bytes: usize,
    /// Uncallable code awaiting reclamation.
    pub dead_bytes: usize,
    /// Smallest native image in the retained module set.
    pub minimum_module_bytes: usize,
    /// Bytes actually stored in the sparse checkpoint.
    pub snapshot_bytes: usize,
    /// Completed automatic Store compactions.
    pub compactions: u64,
}

/// What one [`NativeSession::run`] did, by input number, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    /// The inputs that ran again as before.
    pub kept: Vec<u32>,
    /// The stopped or cancelled inputs it skipped
    /// (`cli.repl.rebuild.stopped`).
    pub skipped: Vec<u32>,
    /// The first input that no longer replays, then every later input
    /// (`cli.repl.rebuild.prefix`); empty when all were kept.
    pub dropped: Vec<u32>,
    /// Why the first dropped input was dropped.
    pub reason: Option<String>,
    /// How the new input ended: its outcome, as `hd run` answers it, and
    /// its journal `End`. `None` when no new input was asked for, or an
    /// input was dropped, so it did not run.
    pub live: Option<(RunEnd, End)>,
}

/// Interrupts the input a `NativeSession` is running. It is `Send +
/// Sync` and cheap to clone, for a Ctrl-C handler on another thread. An
/// input that computes traps at the next epoch tick (about ten
/// milliseconds) or host call, reported as `stopped` (`cli.repl.stop`).
/// An input that waits on the host is cancelled at once, its `defer`
/// suites run, reported as `cancelled` (`cli.repl.cancel`). Either way it
/// ends as a panicking input does. Call [`Stopper::clear`] when the REPL
/// takes a new line before compiling it, so a stop pressed while compiling
/// still reaches the input (#3413).
#[derive(Clone)]
pub struct Stopper {
    flag: Arc<AtomicBool>,
    waker: Waker,
}

impl Stopper {
    pub fn stop(&self) {
        self.flag.store(true, Ordering::Relaxed);
        self.waker.wake();
    }

    /// Drops any stop recorded before a new input is taken.
    pub fn clear(&self) {
        self.flag.store(false, Ordering::Relaxed);
    }
}

impl NativeEngine {
    /// A session with no input yet, its standard streams on `io`, backed by
    /// the session journal stage `journal`.
    pub fn session(
        &self,
        setup: &HostSetup,
        io: HostIo,
        journal: SharedStage,
    ) -> Result<NativeSession, StartError> {
        // A stop of an input that computes is an epoch callback's.
        if !self.config.epochs {
            return Err(StartError::Refused(
                "a session stops its inputs through epoch checks, which this engine leaves out"
                    .into(),
            ));
        }
        let mut host = Host::new(
            io,
            setup.args.clone(),
            setup.program.clone(),
            setup.grants.clone(),
            setup.limits.wall_ms,
            crate::Network::ALL,
        );
        let flag = Arc::new(AtomicBool::new(false));
        host.interrupt = Some(Arc::clone(&flag));
        let execution = crate::sys::random(16)
            .ok()
            .and_then(|b| <[u8; 16]>::try_from(b).ok())
            .map_or(0, u128::from_le_bytes);
        let recorder = Recorder::new(Arc::clone(&journal), SESSION_CAP, execution);
        host.journal = Some(recorder);
        let mut run = NativeInstance::stopped(
            new_store(&self.engine, host, true)?,
            Arc::clone(&self.engine),
        );
        // Sockets and HTTP clients outlive an input: a later input may use
        // a handle an earlier one opened.
        run.close_on_end = false;
        Ok(NativeSession {
            run,
            linker: Linker::new(&self.engine),
            hosts: HashSet::default(),
            config: self.config,
            profile: self.profile,
            flag,
            journal_backend: journal,
            linked: None,
        })
    }
}

impl NativeSession {
    #[cfg(feature = "testing")]
    pub(crate) fn retention(&mut self) -> Result<SessionRetention, String> {
        let Some(linked) = self.linked.take() else {
            return Ok(SessionRetention::default());
        };
        let result = self
            .linked_live_bytes(&linked)
            .map(|live_bytes| SessionRetention {
                instances: linked.instances.len(),
                modules: linked.modules.len(),
                kept_modules: linked.modules.iter().filter(|part| part.keeps_code).count(),
                shared_extensions: linked
                    .modules
                    .iter()
                    .filter(|part| part.info.epoch != 0 && Arc::strong_count(&part.module) > 1)
                    .count(),
                live_bytes,
                dead_bytes: linked.dead_code_bytes,
                minimum_module_bytes: linked
                    .modules
                    .iter()
                    .map(|part| module_code_bytes(&part.module))
                    .min()
                    .unwrap_or(0),
                snapshot_bytes: linked.checkpoint.as_ref().map_or(0, |checkpoint| {
                    checkpoint
                        .memories
                        .iter()
                        .map(MemoryImage::stored_bytes)
                        .sum()
                }),
                compactions: linked.compactions,
            });
        self.linked = Some(linked);
        result
    }

    /// Runs `wasm` against initialized linked storage, or rebuilds a linked
    /// base from history. `sources` supplies each input's text;
    /// `live` selects a new input to run after restoration or replay. Its
    /// standard output is written before this returns; a panic is reported
    /// on standard error. `Err` means the module or session cannot run,
    /// including an invalid linking ABI or an unavailable store or import.
    pub fn run(
        &mut self,
        wasm: &[u8],
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        let info = SessionInfo::read(wasm)?.ok_or("not a module of a linked session")?;
        let code = hd_base::hash128(wasm);
        let same_code = self
            .linked
            .as_ref()
            .is_some_and(|linked| linked.last_code == Some(code));
        if info.epoch == 0 && live.is_none() && !same_code {
            let module = self.load(wasm, &info)?;
            if sources
                .iter()
                .all(|(number, _)| module.get_export(&format!("hd.init.{number}")).is_some())
            {
                return self.rebuild_linked(module, code, info, sources, None);
            }
        }
        self.run_linked(wasm, code, info, sources, live)
    }

    /// Runs a pre-loaded native-pointer session module (`Module::from_native`,
    /// [`SessionInfo`] v2) against initialized linked storage, or rolls back
    /// via pure journal replay (`hd_run::journal::Replay`) when `live` is
    /// `None` or after Ctrl-C cancellation.
    pub fn run_native(
        &mut self,
        module: Arc<hd_engine::Module>,
        code: Hash128,
        info: SessionInfo,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        if !info.is_native() || module.vmctx_layout().is_none() {
            return Err(
                "run_native requires a v2 SessionInfo and a native-pointer module with VmCtx"
                    .into(),
            );
        }
        self.run_linked_with(code, info, sources, live, Some(module), None)
    }

    /// Replays historical evidence into a fresh linked base, then adopts
    /// that initialized instance. Later inputs import it without replay.
    /// The evidence is the session's own journal, or `journal`.
    fn rebuild_linked(
        &mut self,
        module: Arc<hd_engine::Module>,
        code: Hash128,
        info: SessionInfo,
        sources: &[(u32, &str)],
        journal: Option<&[u8]>,
    ) -> Result<Ran, String> {
        let cap = self.linked.as_ref().map_or_else(
            || {
                self.run
                    .store
                    .data()
                    .journal
                    .as_ref()
                    .map_or(SESSION_CAP, |r| r.cap)
            },
            |linked| linked.cap,
        );
        let source_bytes = journal
            .or_else(|| self.journal())
            .ok_or("the session has no historical journal")?
            .to_vec();
        let (execution, inputs_meta) = self.load_record(&source_bytes)?;
        self.linked = None;
        let (ran, instance) = self.run_record(execution, &inputs_meta, &module, code, sources)?;
        // A divergent suffix must first be removed from the compiler's
        // program. Its declared ABI is not yet the initialized prefix.
        if !ran.dropped.is_empty() || ran.kept.is_empty() {
            return Ok(ran);
        }
        let supplied = source_index(sources);
        let inputs: Vec<_> = ran
            .kept
            .iter()
            .map(|number| {
                supplied
                    .get(number)
                    .map(|text| (*number, (*text).to_owned()))
                    .ok_or_else(|| format!("replayed input {number} has no source"))
            })
            .collect::<Result<_, _>>()?;
        let (number, source) = inputs.last().expect("kept input").clone();
        let bytes = self
            .run
            .store
            .data()
            .journal
            .as_ref()
            .and_then(Recorder::journal)
            .ok_or("the rebuilt journal is missing")?
            .to_vec();
        let native = info.is_native() || module.vmctx_layout().is_some();
        let mut linked = Linked::new(cap, execution, native);
        linked.instances.insert(0, instance);
        linked.epochs = 1;
        linked.last_code = Some(code);
        linked.table_len = info.table_len;
        linked.live_code_bytes = module_code_bytes(&module);
        linked.modules.push(LinkedModule {
            module,
            code,
            info,
            number,
            source,
            data: SESSION_DATA_BASE,
            keeps_code: true,
        });
        linked.sources = inputs;
        linked.archives.push(bytes);
        if !native {
            linked.checkpoint = Some(self.capture_linked(&linked)?);
        }
        self.run.store.data_mut().journal = Some(self.new_recorder(usize::MAX, execution));
        self.linked = Some(linked);
        Ok(ran)
    }

    fn new_recorder(&self, cap: usize, execution: u128) -> Recorder {
        Recorder::new(Arc::clone(&self.journal_backend), cap, execution)
    }

    fn load_record(&self, bytes: &[u8]) -> Result<(u128, Vec<InputMeta>), String> {
        load_record(&self.journal_backend, bytes)
    }

    fn run_linked(
        &mut self,
        wasm: &[u8],
        code: Hash128,
        info: SessionInfo,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        self.run_linked_with(code, info, sources, live, None, Some(wasm))
    }

    fn run_linked_with(
        &mut self,
        code: Hash128,
        info: SessionInfo,
        sources: &[(u32, &str)],
        live: Option<u32>,
        preloaded: Option<Arc<hd_engine::Module>>,
        wasm: Option<&[u8]>,
    ) -> Result<Ran, String> {
        let mut linked = if let Some(linked) = self.linked.take() {
            linked
        } else {
            if live.is_none() {
                return Err("restoring linked storage needs its original provider session".into());
            }
            if info.epoch != 0 {
                return Err("a linked session must start with its base module".into());
            }
            let recorder = self.run.store.data().journal.as_ref().ok_or("no journal")?;
            if recorder.journal().is_none() {
                return Err("the journal is full".into());
            }
            let cap = recorder.cap;
            let execution = recorder.execution;
            self.run
                .store
                .data_mut()
                .journal
                .as_mut()
                .expect("journal")
                .cap = usize::MAX;
            let native = info.is_native()
                || preloaded
                    .as_ref()
                    .is_some_and(|m| m.vmctx_layout().is_some());
            Linked::new(cap, execution, native)
        };
        let result = (|| {
            if linked.restore_failed.is_some() {
                return Err(
                    "the linked restore failed; rebuild from its historical journal".into(),
                );
            }
            let supplied = source_index(sources);
            for (number, previous) in &linked.sources {
                if supplied.get(number).copied() != Some(previous.as_str()) {
                    return Err(format!("input {number} needs a session rebuild"));
                }
            }
            let mut ran = Ran {
                kept: linked.sources.iter().map(|(number, _)| *number).collect(),
                skipped: linked.cancelled.into_iter().collect(),
                ..Ran::default()
            };
            if live.is_none() {
                if linked.last_code != Some(code) {
                    return Err("changed session code needs a historical rebuild".into());
                }
                let interrupt = self.run.store.data_mut().interrupt.take();
                let restored = if linked.native {
                    self.rollback_native_linked(&mut linked)
                } else {
                    self.restore_linked(&mut linked)
                };
                self.run.store.data_mut().interrupt = interrupt;
                self.flag.store(false, Ordering::Relaxed);
                restored?;
                return Ok(ran);
            }
            if linked.cancelled.is_some() {
                // Keep a stop pressed while compiling the new input from
                // aborting rollback of the previous cancelled one (#3413).
                let interrupt = self.run.store.data_mut().interrupt.take();
                let restored = if linked.native {
                    self.rollback_native_linked(&mut linked)
                } else {
                    self.restore_linked(&mut linked)
                };
                self.run.store.data_mut().interrupt = interrupt;
                restored?;
            }
            let number = live.expect("live input");
            let source = supplied
                .get(&number)
                .copied()
                .ok_or_else(|| format!("input {number} has no text"))?;
            if info.epoch != linked.epochs || info.table_len < linked.table_len {
                return Err("the module is not an extension of this initialized session".into());
            }
            let module = match preloaded {
                Some(module) => module,
                None => self.load(wasm.ok_or("missing session Wasm bytes")?, &info)?,
            };
            // cost: inspect only this new module's exports. Exported code
            // or new table slots can be called by a later input.
            let keeps_code = info.epoch == 0
                || info.table_len > linked.table_len
                || module
                    .exports()
                    .any(|export| export.name().starts_with("hd.session.f."));
            let mut part = LinkedModule {
                module,
                code,
                info,
                number,
                source: source.to_owned(),
                data: 0,
                keeps_code,
            };
            // A stop is for the input, not the linked module setup before
            // it. In particular, `hd.session.alloc` may call `rt:alloc`;
            // an interrupt there used to escape as an input setup error.
            // Preserve `self.flag` so a Ctrl-C pressed while compiling or
            // instantiating the input still ends it (#3413).
            let interrupt = self.run.store.data_mut().interrupt.take();
            let instantiated =
                self.instantiate_linked(&part, &mut linked.instances, &linked.globals, None);
            self.run.store.data_mut().interrupt = interrupt;
            part.data = instantiated?;
            linked.history.take();
            let instance = *linked
                .instances
                .get(&part.info.epoch)
                .ok_or("missing new session instance")?;
            let outcome = self.input(instance, number, source, part.code)?;
            let cancelled = matches!(outcome.1, End::Stopped | End::Cancelled);
            ran.live = Some(outcome);
            if cancelled {
                linked.cancelled = Some(number);
                return Ok(ran);
            }
            linked.sources.push((number, source.to_owned()));
            linked.epochs = part
                .info
                .epoch
                .checked_add(1)
                .ok_or("session epoch overflow")?;
            linked.last_code = Some(part.code);
            linked.table_len = part.info.table_len;
            let code_bytes = module_code_bytes(&part.module);
            if part.keeps_code {
                linked.live_code_bytes = linked.live_code_bytes.saturating_add(code_bytes);
            } else {
                linked.dead_code_bytes = linked.dead_code_bytes.saturating_add(code_bytes);
            }
            linked.modules.push(part);
            if !linked.native {
                let compact = linked.dead_code_bytes >= self.linked_live_bytes(&linked)?;
                let journal = self
                    .run
                    .store
                    .data()
                    .journal
                    .as_ref()
                    .and_then(Recorder::journal)
                    .ok_or("the linked journal is full")?;
                if journal.len() > linked.cap || compact {
                    let archive = journal.to_vec();
                    linked.checkpoint = Some(self.capture_linked(&linked)?);
                    linked.archives.push(archive);
                    self.run.store.data_mut().journal =
                        Some(self.new_recorder(usize::MAX, linked.execution));
                }
                if compact {
                    linked.modules.retain(|part| part.keeps_code);
                    // A late Stop belongs to the completed input, not to
                    // maintenance of its already-committed state.
                    let interrupt = self.run.store.data_mut().interrupt.take();
                    let restored = self.restore_linked(&mut linked);
                    self.run.store.data_mut().interrupt = interrupt;
                    self.flag.store(false, Ordering::Relaxed);
                    restored?;
                    linked.dead_code_bytes = 0;
                    #[cfg(feature = "testing")]
                    {
                        linked.compactions += 1;
                    }
                }
            }
            Ok(ran)
        })();
        self.linked = Some(linked);
        result
    }

    /// The engine cannot release instances inside a store. Like a copying
    /// collector, rebuild when dead code pays for visiting the live state.
    fn linked_live_bytes(&mut self, linked: &Linked) -> Result<usize, String> {
        let base = linked.instances.get(&0).ok_or("missing session base")?;
        let store = &mut self.run.store;
        let mut bytes = linked.live_code_bytes;
        if !linked.native {
            // cost: two memory sizes, not a scan of the session or its history.
            // Charge two word scans (capture and restore) even for an empty
            // heap. Also budget the previous image's nonzero granules at full
            // size for copying. Like Go's mgcpacer, estimate the next cycle
            // from the last live set. Even if every page changes, the scan
            // floor bounds bytes visited per byte of reclaimed code.
            for (index, name) in MEMORIES.into_iter().enumerate() {
                let memory = base
                    .get_memory(&mut *store, name)
                    .ok_or("missing session memory")?;
                let len = memory.data_size(&*store);
                let scans = len.div_ceil(std::mem::size_of::<usize>()).saturating_mul(2);
                let copied = linked.checkpoint.as_ref().map_or(0, |c| {
                    c.memories[index]
                        .pages
                        .len()
                        .saturating_mul(MemoryImage::GRANULE)
                });
                bytes = bytes.saturating_add(len.min(scans.saturating_add(copied)));
            }
        }
        Ok(bytes
            .saturating_add(
                linked
                    .globals
                    .len()
                    .saturating_mul(std::mem::size_of::<((u32, String), hd_engine::Global)>()),
            )
            .saturating_add(
                (linked.table_len as usize).saturating_mul(std::mem::size_of::<usize>()),
            ))
    }

    fn instantiate_linked(
        &mut self,
        part: &LinkedModule,
        instances: &mut HashMap<u32, hd_engine::Instance>,
        globals: &HashMap<(u32, String), hd_engine::Global>,
        checkpoint: Option<&Checkpoint>,
    ) -> Result<u64, String> {
        let mut data = 0_u64;
        let wide = part.info.is_native();
        if part.info.epoch > 0 {
            let base = *instances.get(&0).ok_or("missing session base")?;
            let store = &mut self.run.store;
            if checkpoint.is_some() {
                data = part.data;
            } else if base.vmctx_ptr(&*store).is_some() {
                // A program for the system's own memory reads the host's. The
                // word before the data is a count of 0, as of any static object.
                let words = part.info.data_bytes.div_ceil(8) as usize + 1;
                let block = (0..words).map(|_| AtomicU64::new(0)).collect::<Box<[_]>>();
                data = block[1..].as_ptr() as u64;
                store.data_mut().session_data.push(block);
            } else if wide {
                let bytes = u64::from(part.info.data_bytes)
                    .checked_add(8)
                    .ok_or("session data overflow")?;
                let alloc = base
                    .get_typed_func::<i64, i64>(&mut *store, "hd.session.alloc")
                    .map_err(|e| e.to_string())?;
                let block = alloc
                    .call(&mut *store, bytes.cast_signed())
                    .map_err(|e| e.to_string())?
                    .cast_unsigned();
                let heap = base
                    .get_memory(&mut *store, "hd.session.heap")
                    .ok_or("missing session heap")?;
                let at = usize::try_from(block).map_err(|_| "session data address overflow")?;
                heap.write(&mut *store, at, &[0; 8])
                    .map_err(|e| e.to_string())?;
                data = block
                    .checked_add(8)
                    .ok_or("session data address overflow")?;
            } else {
                let bytes = part
                    .info
                    .data_bytes
                    .checked_add(8)
                    .ok_or("session data overflow")?;
                let alloc = base
                    .get_typed_func::<i32, i32>(&mut *store, "hd.session.alloc")
                    .map_err(|e| e.to_string())?;
                let block = alloc
                    .call(&mut *store, bytes.cast_signed())
                    .map_err(|e| e.to_string())?
                    .cast_unsigned();
                let heap = base
                    .get_memory(&mut *store, "hd.session.heap")
                    .ok_or("missing session heap")?;
                heap.write(&mut *store, block as usize, &[0; 8])
                    .map_err(|e| e.to_string())?;
                data = u64::from(
                    block
                        .checked_add(8)
                        .ok_or("session data address overflow")?,
                );
            }
            if !wide || part.info.table_len > 0 || checkpoint.is_some() {
                let table = base
                    .get_table(&mut *store, "hd.session.table")
                    .ok_or("missing session table")?;
                let length = checkpoint.map_or(u64::from(part.info.table_len), |c| c.table_len);
                let size = table.size(&*store);
                if size < length {
                    table
                        .grow(&mut *store, length - size, hd_engine::Ref::Func(None))
                        .map_err(|e| e.to_string())?;
                }
            }
            self.linker.allow_shadowing(true);
            for import in part.module.imports().filter(|i| session_import(i.module())) {
                let value = if import.module() == "hd:session" && import.name() == "data" {
                    let (ty, val) = if wide {
                        (
                            hd_engine::GlobalType::new(
                                hd_engine::ValType::I64,
                                hd_engine::Mutability::Const,
                            ),
                            hd_engine::Val::I64(data.cast_signed()),
                        )
                    } else {
                        let data32 = u32::try_from(data)
                            .map_err(|_| "session data address overflows 32 bits")?;
                        (
                            hd_engine::GlobalType::new(
                                hd_engine::ValType::I32,
                                hd_engine::Mutability::Const,
                            ),
                            hd_engine::Val::I32(data32.cast_signed()),
                        )
                    };
                    let global =
                        hd_engine::Global::new(&mut *store, ty, val).map_err(|e| e.to_string())?;
                    hd_engine::Extern::Global(global)
                } else {
                    let epoch: u32 = import
                        .module()
                        .strip_prefix("hd:session:")
                        .ok_or("unknown session import")?
                        .parse()
                        .map_err(|_| "bad session epoch")?;
                    if let Some(instance) = instances.get(&epoch) {
                        instance
                            .get_export(&mut *store, import.name())
                            .ok_or("missing session export")?
                    } else {
                        let global = globals
                            .get(&(epoch, import.name().to_owned()))
                            .ok_or("missing session epoch or carried global")?;
                        hd_engine::Extern::Global(*global)
                    }
                };
                self.linker
                    .define(&*store, import.module(), import.name(), value)
                    .map_err(|e| e.to_string())?;
                self.hosts
                    .insert((import.module().to_owned(), import.name().to_owned()));
            }
        }
        let instance = self.instantiate(&part.module)?;
        let store = &mut self.run.store;
        if part.info.epoch == 0 {
            if let Some(checkpoint) = checkpoint {
                for image in &checkpoint.memories {
                    let memory = instance
                        .get_memory(&mut *store, image.name)
                        .ok_or("missing session memory")?;
                    let pages = (image.len as u64).div_ceil(65536);
                    let size = memory.size(&*store);
                    if size < pages {
                        memory
                            .grow(&mut *store, pages - size)
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        } else if checkpoint.is_none() {
            if wide {
                if instance.vmctx_ptr(&*store).is_some() {
                    #[allow(unsafe_code)]
                    // SAFETY: `data..data + data_bytes` was allocated by
                    // `hd.session.alloc` above and is owned by this session.
                    unsafe {
                        relocate_64_raw(
                            data,
                            part.info.data_bytes as usize,
                            SESSION_DATA_BASE,
                            &part.info.relocations,
                        )?;
                    }
                } else {
                    let memory = instance
                        .get_memory(&mut *store, "hd.session.heap")
                        .ok_or("missing session heap")?;
                    let start = usize::try_from(data).map_err(|_| "session relocation overflow")?;
                    let end = start
                        .checked_add(part.info.data_bytes as usize)
                        .ok_or("session relocation overflow")?;
                    let segment = memory
                        .data_mut(&mut *store)
                        .get_mut(start..end)
                        .ok_or("session relocation is outside its static segment")?;
                    relocate_64(segment, data, SESSION_DATA_BASE, &part.info.relocations)?;
                }
            } else {
                let data32 =
                    u32::try_from(data).map_err(|_| "session data address overflows 32 bits")?;
                let memory = instance
                    .get_memory(&mut *store, "hd.session.heap")
                    .ok_or("missing session heap")?;
                for offset in &part.info.relocations {
                    let at = data32
                        .checked_add(*offset)
                        .ok_or("session relocation overflow")?
                        as usize;
                    let mut word = [0; 4];
                    memory
                        .read(&*store, at, &mut word)
                        .map_err(|e| e.to_string())?;
                    let value = u32::from_le_bytes(word)
                        .wrapping_add(data32)
                        .wrapping_sub(16);
                    memory
                        .write(&mut *store, at, &value.to_le_bytes())
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        instances.insert(part.info.epoch, instance);
        Ok(data)
    }

    fn capture_linked(&mut self, linked: &Linked) -> Result<Checkpoint, String> {
        let store = &mut self.run.store;
        let base = *linked.instances.get(&0).ok_or("missing session base")?;
        let mut memories = Vec::new();
        for name in MEMORIES {
            let memory = base
                .get_memory(&mut *store, name)
                .ok_or("missing session memory")?;
            memories.push(MemoryImage::capture(name, memory.data(&*store)));
        }
        let mut globals = Vec::new();
        // cost: every retained instance/export and carried global once.
        for (&epoch, instance) in &linked.instances {
            let exported: Vec<_> = instance
                .exports(&mut *store)
                .filter_map(|e| {
                    let name = e.name().to_owned();
                    name.starts_with("hd.session.g.")
                        .then(|| e.into_global().map(|g| (name, g)))
                        .flatten()
                })
                .collect();
            for (name, global) in exported {
                let value = global.get(&mut *store);
                if !matches!(
                    value,
                    hd_engine::Val::I32(_)
                        | hd_engine::Val::I64(_)
                        | hd_engine::Val::F32(_)
                        | hd_engine::Val::F64(_)
                        | hd_engine::Val::V128(_)
                ) {
                    return Err("a session global is not numeric".into());
                }
                globals.push(SavedGlobal {
                    epoch,
                    name,
                    ty: global.ty(&*store),
                    value,
                });
            }
        }
        for ((epoch, name), global) in &linked.globals {
            globals.push(SavedGlobal {
                epoch: *epoch,
                name: name.clone(),
                ty: global.ty(&*store),
                value: global.get(&mut *store),
            });
        }
        let table_len = base
            .get_table(&mut *store, "hd.session.table")
            .ok_or("missing session table")?
            .size(&*store);
        Ok(Checkpoint {
            memories,
            globals,
            epochs: linked.epochs,
            table_len,
        })
    }

    /// Native-mode Ctrl-C rollback: tears down the entire native session
    /// `Store` (all `VmCtx` instances, OS-heap allocations, and pending host
    /// ops) and replays every kept (non-cancelled) input in epoch order via
    /// [`hd_run::journal::Replay`]. Never touches linear-memory `MemoryImage`
    /// 4 KiB page diffs.
    ///
    /// Cost: O(kept inputs) fresh instantiations and journal-replayed host
    /// calls, zero live host I/O.
    fn rollback_native_linked(&mut self, linked: &mut Linked) -> Result<(), String> {
        let current = self
            .run
            .store
            .data()
            .journal
            .as_ref()
            .and_then(Recorder::journal)
            .ok_or("missing active journal")?
            .to_vec();
        let full_bytes = if linked.archives.is_empty() {
            current
        } else {
            let mut chunks: Vec<&[u8]> = linked.archives.iter().map(Vec::as_slice).collect();
            if !current.is_empty() {
                chunks.push(&current);
            }
            if chunks.len() == 1 {
                chunks[0].to_vec()
            } else {
                join_chunks(&self.journal_backend, &chunks)?
            }
        };
        let mut recorded_inputs = if full_bytes.is_empty() {
            Vec::new()
        } else {
            self.load_record(&full_bytes)?.1
        };
        recorded_inputs.retain(|input| {
            Some(input.number) != linked.cancelled
                && !matches!(input.end, Some(End::Stopped | End::Cancelled))
        });
        linked.restore_failed = Some(full_bytes);
        linked.history.take();
        linked.instances.clear();
        linked.globals.clear();
        linked.checkpoint = None;
        linked.archives.clear();
        let recorder = self.new_recorder(usize::MAX, linked.execution);
        self.restart(recorder)?;
        if recorded_inputs.len() != linked.modules.len() {
            return Err("the native session journal does not match its kept inputs".into());
        }
        let mut instances = HashMap::default();
        let globals = HashMap::default();
        let mut data_offsets = Vec::with_capacity(linked.modules.len());
        for (part, input) in linked.modules.iter().zip(&recorded_inputs) {
            if part.number != input.number || !input.ran(&part.source) {
                return Err("the native session journal does not match its session input".into());
            }
            data_offsets.push(self.instantiate_linked(part, &mut instances, &globals, None)?);
            let instance = *instances
                .get(&part.info.epoch)
                .ok_or("missing native replay instance")?;
            self.replay(instance, input, &part.source, part.code)?;
        }
        linked.instances = instances;
        linked.globals = globals;
        for (part, data) in linked.modules.iter_mut().zip(data_offsets) {
            part.data = data;
        }
        linked.cancelled = None;
        linked.restore_failed = None;
        linked.history.take();
        Ok(())
    }

    fn restore_linked(&mut self, linked: &mut Linked) -> Result<(), String> {
        let bytes = self
            .run
            .store
            .data()
            .journal
            .as_ref()
            .and_then(Recorder::journal)
            .ok_or("missing active journal")?
            .to_vec();
        let mut tail_inputs = if bytes.is_empty() {
            Vec::new()
        } else {
            self.load_record(&bytes)?.1
        };
        tail_inputs.retain(|input| Some(input.number) != linked.cancelled);
        linked.restore_failed = Some(bytes);
        linked.history.take();
        linked.instances.clear();
        linked.globals.clear();
        let recorder = self.new_recorder(usize::MAX, linked.execution);
        self.restart(recorder)?;
        let mut instances = HashMap::default();
        let mut globals = HashMap::default();
        let mut data_offsets = Vec::new();
        let epoch = linked.checkpoint.as_ref().map_or(0, |c| c.epochs);
        let count = linked
            .modules
            .partition_point(|part| part.info.epoch < epoch);
        // cost: one visit per retained module/global, not per historical
        // input. Epoch keys stay stable when an earlier instance is gone.
        let retained: HashSet<_> = linked.modules[..count]
            .iter()
            .map(|part| part.info.epoch)
            .collect();
        if let Some(checkpoint) = &linked.checkpoint {
            for saved in &checkpoint.globals {
                if !retained.contains(&saved.epoch) {
                    let global =
                        hd_engine::Global::new(&mut self.run.store, saved.ty.clone(), saved.value)
                            .map_err(|error| error.to_string())?;
                    globals.insert((saved.epoch, saved.name.clone()), global);
                }
            }
        }
        for part in &linked.modules[..count] {
            self.instantiate_linked(part, &mut instances, &globals, linked.checkpoint.as_ref())?;
        }
        if let Some(checkpoint) = &linked.checkpoint {
            let store = &mut self.run.store;
            let base = instances.get(&0).ok_or("missing checkpoint base")?;
            for image in &checkpoint.memories {
                let memory = base
                    .get_memory(&mut *store, image.name)
                    .ok_or("missing checkpoint memory")?;
                // New instances install their original data segments. Clear
                // those too: a zero in the saved image must remain zero.
                MemoryImage::clear_initial_data(memory.data_mut(&mut *store));
                for (offset, bytes) in &image.pages {
                    memory
                        .write(&mut *store, *offset, bytes)
                        .map_err(|error| error.to_string())?;
                }
            }
            for saved in &checkpoint.globals {
                let global = if let Some(instance) = instances.get(&saved.epoch) {
                    instance
                        .get_global(&mut *store, &saved.name)
                        .ok_or("missing checkpoint global")?
                } else {
                    *globals
                        .get(&(saved.epoch, saved.name.clone()))
                        .ok_or("missing carried checkpoint global")?
                };
                if matches!(saved.ty.mutability(), hd_engine::Mutability::Var) {
                    global
                        .set(&mut *store, saved.value)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        if tail_inputs.len() != linked.modules.len() - count {
            return Err("the active journal does not match its session epochs".into());
        }
        for (part, input) in linked.modules[count..].iter().zip(&tail_inputs) {
            if part.number != input.number || !input.ran(&part.source) {
                return Err("the active journal does not match its session input".into());
            }
            data_offsets.push(self.instantiate_linked(part, &mut instances, &globals, None)?);
            let instance = *instances
                .get(&part.info.epoch)
                .ok_or("missing replay instance")?;
            self.replay(instance, input, &part.source, part.code)?;
        }
        linked.instances = instances;
        linked.globals = globals;
        for (part, data) in linked.modules[count..].iter_mut().zip(data_offsets) {
            part.data = data;
        }
        linked.cancelled = None;
        linked.restore_failed = None;
        linked.history.take();
        Ok(())
    }

    /// Rebuilds the session in linked base `wasm` from another session's
    /// `journal`: one the JS host recorded, which must replay here as the
    /// session's own does.
    #[cfg(feature = "testing")]
    pub(crate) fn run_from(
        &mut self,
        journal: &[u8],
        wasm: &[u8],
        sources: &[(u32, &str)],
    ) -> Result<Ran, String> {
        let info = SessionInfo::read(wasm)?.ok_or("not a module of a linked session")?;
        self.rebuild_linked(
            self.load(wasm, &info)?,
            hd_base::hash128(wasm),
            info,
            sources,
            Some(journal),
        )
    }

    /// Replays `inputs` into a new instance of `module`, skipping
    /// stopped ones; after a divergence, replays the kept ones again.
    fn run_record(
        &mut self,
        execution: u128,
        inputs: &[InputMeta],
        module: &hd_engine::Module,
        code: Hash128,
        sources: &[(u32, &str)],
    ) -> Result<(Ran, hd_engine::Instance), String> {
        let supplied = source_index(sources);
        let mut ran = Ran::default();
        let recorder = self.new_recorder(usize::MAX, execution);
        self.restart(recorder)?;
        let instance = self.instantiate(module)?;
        // The kept inputs, for a second start.
        let mut kept: Vec<(&InputMeta, &str)> = Vec::new();
        for (at, input) in inputs.iter().enumerate() {
            if matches!(input.end, Some(End::Stopped | End::Cancelled)) {
                ran.skipped.push(input.number);
                continue;
            }
            let replayed = match supplied.get(&input.number).copied() {
                Some(text) if input.ran(text) => {
                    self.replay(instance, input, text, code).map(|()| text)
                }
                Some(_) => Err(format!(
                    "input {} is not the text the session ran",
                    input.number
                )),
                None => Err(format!("input {} is not in the session", input.number)),
            };
            match replayed {
                Ok(text) => {
                    ran.kept.push(input.number);
                    kept.push((input, text));
                }
                Err(reason) => {
                    ran.dropped = inputs[at..].iter().map(|i| i.number).collect();
                    ran.reason = Some(reason);
                    break;
                }
            }
        }
        let mut instance = instance;
        if !ran.dropped.is_empty() {
            let recorder = self.new_recorder(usize::MAX, execution);
            self.restart(recorder)?;
            instance = self.instantiate(module)?;
            for (input, text) in kept {
                self.replay(instance, input, text, code)
                    .map_err(|e| format!("the rebuild did not repeat itself: {e}"))?;
            }
        }
        Ok((ran, instance))
    }

    /// Runs input `input` again from `instance`, with its host calls and
    /// wakes served from its record and its output dropped. `Err` is a
    /// divergence: it asked for what the record does not hold, or ended
    /// otherwise.
    fn replay(
        &mut self,
        instance: hd_engine::Instance,
        input: &InputMeta,
        source: &str,
        code: Hash128,
    ) -> Result<(), String> {
        let replay = Replay::new(Arc::clone(&self.journal_backend), input.index)?;
        let host = self.run.store.data_mut();
        host.replay = Some(replay);
        host.muted = true;
        // A stop is for the new input, the one the user sees run: it waits
        // until the replay is done.
        let interrupt = host.interrupt.take();
        let result = self.input(instance, input.number, source, code);
        let host = self.run.store.data_mut();
        host.muted = false;
        host.interrupt = interrupt;
        let mut replay = host
            .replay
            .take()
            .ok_or("the replay ended before its input")?;
        let (_, end) = result?;
        replay.end(end)
    }

    /// Runs input `number` of the text `source` from `instance`'s exports
    /// `hd.init.N` and `hd.poll.N`, recording it, and answers how it ended
    /// and its `End` row. After one that did not end with status 0, it
    /// resets the instance for the next.
    fn input(
        &mut self,
        instance: hd_engine::Instance,
        number: u32,
        source: &str,
        code: Hash128,
    ) -> Result<(RunEnd, End), String> {
        let host = self.run.store.data_mut();
        // A panic or standard error of an earlier input does not hide this
        // one's internal error.
        host.reported = false;
        if let Some(journal) = host.journal.as_mut() {
            journal.input(number, source.as_bytes(), code);
        }
        self.run.halt = None;
        self.run.last_trapped = false;
        let result = self.run_entry(
            instance,
            &format!("hd.init.{number}"),
            &format!("hd.poll.{number}"),
        );
        let end = self.ended(&result)?;
        let live = self.run.store.data().replay.is_none();
        // An input that failed to run is an outcome too.
        let outcome = result.unwrap_or_else(RunEnd::Internal);
        if outcome != RunEnd::Exit(0) {
            if live {
                // The stop is spent when the input ends. Keep a repeated
                // request from interrupting the runtime reset between
                // inputs; that is session setup, not user code.
                let interrupt = self.run.store.data_mut().interrupt.take();
                let reset = self.reset(instance);
                self.run.store.data_mut().interrupt = interrupt;
                self.flag.store(false, Ordering::Relaxed);
                reset?;
            } else {
                self.reset(instance)?;
            }
        } else if live {
            self.flag.store(false, Ordering::Relaxed);
        }
        Ok((outcome, end))
    }

    /// How the input that ran ended, as its `End` row says, which this
    /// writes.
    fn ended(&mut self, result: &Result<RunEnd, String>) -> Result<End, String> {
        let end = match (result, self.run.halt) {
            (Ok(_), Some(halt)) => halt,
            (Ok(RunEnd::Exit(_)), None) if self.run.last_trapped => End::Trapped,
            (Ok(RunEnd::Exit(status)), None) => End::Exit(*status),
            (Ok(RunEnd::Panic { .. } | RunEnd::Stopped | RunEnd::Cancelled), None) => End::Trapped,
            (Ok(RunEnd::Internal(_) | RunEnd::Diverged) | Err(_), _) => End::Failed,
        };
        if let Some(journal) = self.run.store.data_mut().journal.as_mut() {
            journal.end(end)?;
        }
        Ok(end)
    }

    /// Instantiates the session program, whose host imports this defines.
    /// `Err` is a module the session cannot instantiate.
    fn instantiate(&mut self, module: &hd_engine::Module) -> Result<hd_engine::Instance, String> {
        define_session(&mut self.linker, module, self.profile, &mut self.hosts)?;
        self.linker
            .instantiate(&mut self.run.store, module)
            .map_err(|error| format!("{error:#}"))
    }

    /// Runs an input from `instance`'s entry exports `init` and `poll`, as
    /// a program's entry runs, and answers how it ended. A panic is
    /// reported on standard error and ends it with status 3.
    fn run_entry(
        &mut self,
        instance: hd_engine::Instance,
        init: &str,
        poll: &str,
    ) -> Result<RunEnd, String> {
        self.run.enter(instance, init, poll).map_err(|e| match e {
            StartError::Refused(m) | StartError::Engine(m) => m,
        })?;
        // A Ctrl-C pressed while the input compiled or instantiated (#3413)
        // ends it before any guest code runs; replayed inputs take `interrupt`
        // out of the host first so they are unaffected.
        if self
            .run
            .store
            .data()
            .interrupt
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Ok(self.run.interrupt_before_start());
        }
        let outcome = match self.run.init() {
            RunEnd::Exit(0) => hd_run::drive(&mut self.run, usize::MAX),
            other => other,
        };
        if matches!(outcome, RunEnd::Panic { .. }) {
            self.run.last_trapped = true;
            outcome.report(|text| self.run.store.data_mut().err(text))?;
        }
        self.run.store.data_mut().drain_output();
        Ok(outcome)
    }

    /// The session's journal so far, or `None` once recording stopped at
    /// its cap.
    #[must_use]
    pub fn journal(&self) -> Option<&[u8]> {
        let current = self.run.store.data().journal.as_ref()?.journal()?;
        let Some(linked) = &self.linked else {
            return Some(current);
        };
        let tail = linked.restore_failed.as_deref().unwrap_or(current);
        if linked.archives.is_empty() {
            return Some(tail);
        }
        Some(linked.history.get_or_init(|| {
            let mut chunks: Vec<_> = linked.archives.iter().map(Vec::as_slice).collect();
            if !tail.is_empty() {
                chunks.push(tail);
            }
            if chunks.len() == 1 {
                chunks[0].to_vec()
            } else {
                join_chunks(&self.journal_backend, &chunks)
                    .expect("the session recorded complete journal epochs")
            }
        }))
    }

    /// Forget the guest inputs after a rebuild drops the entire prefix,
    /// keeping the same provider and its configured journal threshold.
    pub fn clear(&mut self) -> Result<(), String> {
        let cap = self.linked.as_ref().map_or_else(
            || {
                self.run
                    .store
                    .data()
                    .journal
                    .as_ref()
                    .map_or(SESSION_CAP, |r| r.cap)
            },
            |linked| linked.cap,
        );
        let execution = self
            .linked
            .as_ref()
            .map(|linked| linked.execution)
            .or_else(|| {
                self.run
                    .store
                    .data()
                    .journal
                    .as_ref()
                    .filter(|j| j.journal().is_some())
                    .map(|r| r.execution)
            })
            .ok_or("the session has no journal")?;
        let recorder = self.new_recorder(cap, execution);
        self.restart(recorder)?;
        self.linked = None;
        Ok(())
    }

    /// True once, after the input in which the journal passed its cap and
    /// recording stopped: the REPL then says that the session can run no
    /// further input.
    pub fn take_journal_notice(&mut self) -> bool {
        self.run
            .store
            .data_mut()
            .journal
            .as_mut()
            .is_some_and(Recorder::take_notice)
    }

    /// The host calls the session made, not served from a record.
    #[cfg(feature = "testing")]
    pub(crate) fn host_calls(&self) -> u64 {
        self.run.store.data().calls
    }

    /// A handle that stops or cancels the running input from another
    /// thread.
    #[must_use]
    pub fn stopper(&self) -> Stopper {
        Stopper {
            flag: Arc::clone(&self.flag),
            waker: self.run.store.data().reactor.waker(),
        }
    }

    /// Compiles the session program, or names the first import that does
    /// not run on `native` yet.
    fn load(&self, wasm: &[u8], info: &SessionInfo) -> Result<Arc<hd_engine::Module>, String> {
        let imports = hd_run::module_imports(wasm)?;
        if let Some((m, n)) = imports
            .iter()
            .find(|(m, n)| !(supported(m, n, self.profile) || session_import(m)))
        {
            return Err(unsupported_message(m, n));
        }
        let shared = cache::ondemand(&self.config)?;
        // Each extension names a unique epoch. Replay uses LinkedModule
        // directly, so the engine LRU would pin an extra generation after
        // Store compaction. Keep the per-function code cache in both paths.
        if info.epoch != 0 {
            crate::code_cache::compile(&shared.engine, None, wasm).map(Arc::new)
        } else {
            shared.cache.get_or_compile(&shared.engine, None, wasm)
        }
        .map_err(|e| format!("{e:#}"))
    }

    /// After an input that did not end with status 0: drops the host
    /// operations it left pending, a panicking or stopped input's or a
    /// timer a cancel did not abort, so none wakes a later input or hides
    /// its deadlock. Inputs run one at a time and one that ends with
    /// status 0 has finished every operation it started, so each one left
    /// is this input's. Then `hd.reset` clears the runtime state a trap
    /// leaves set.
    fn reset(&mut self, instance: hd_engine::Instance) -> Result<(), String> {
        let store = &mut self.run.store;
        store.data_mut().drop_pending();
        let Some(reset) = instance.get_func(&mut *store, "hd.reset") else {
            return Ok(());
        };
        reset
            .typed::<(), ()>(&*store)
            .and_then(|f| f.call(&mut *store, ()))
            .map_err(|e| format!("`hd.reset`: {e:#}"))
    }

    /// Replaces the store with a new one over the same host, whose journal
    /// starts again as `journal`.
    fn restart(&mut self, journal: Recorder) -> Result<(), String> {
        let engine = Arc::clone(self.run.engine());
        let mut host = std::mem::replace(self.run.store.data_mut(), Host::placeholder());
        host.restart(journal);
        // A session's engine has epoch checks (`NativeEngine::session`).
        let store = new_store(&engine, host, true).map_err(|e| match e {
            StartError::Refused(m) | StartError::Engine(m) => m,
        })?;
        let mut run = NativeInstance::stopped(store, Arc::clone(&engine));
        run.close_on_end = false;
        self.run = run;
        self.linker = Linker::new(&engine);
        self.hosts.clear();
        Ok(())
    }
}
