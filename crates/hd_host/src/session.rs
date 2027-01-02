//! A REPL session on `native` (spec `cli.repl.*`; `docs/compiler/live-execution.md`
//! §4 and §5).
//!
//! A linked session retains initialized code epochs in one Store. Its
//! first module owns the table and the allocator; later modules import the
//! earlier epochs and run only their new input. The session keeps each module,
//! and undoes a stopped input by a replay of the others into a new store: its
//! memory is the system's, whose addresses are the process's own, so no copy of
//! it could be put back.
//!
//! The record of what the inputs asked the host is the program hd's
//! (`selfhost/src/durable/session.hd`), behind the boundary that a durable
//! run's calls cross too (`host/boundary.rs`).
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

use hd_base::{Hash128, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};

use hd_engine::Linker;
use hd_run::durable::{End, Input, Pipe, SharedStage};
use hd_run::{HostSetup, Instance, RunEnd, StartError};

use crate::cache;
use crate::engine::{EngineConfig, NativeEngine, new_store};
use crate::host::{Host, HostIo, Wrapped, define_session, supported, unsupported_message};
use crate::instance::NativeInstance;
use crate::runtime::reactor::Waker;

/// Private compiler/host ABI, absent from ordinary programs.
///
/// Its version is `2`: a module over the system's memory, whose data is its own,
/// and which shares the `VmCtx` of the session's first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub epoch: u32,
    pub table_len: u32,
}

/// The program of an input: Wasm, or the code that hd made of it.
struct Program<'a> {
    /// What it says of itself, or all of it.
    says: &'a [u8],
    /// Tells it from the session's other modules.
    code: Hash128,
    native: Option<&'a hd_run::artifact::Native>,
}

fn leb(bytes: &[u8], at: &mut usize) -> Result<usize, String> {
    hd_base::leb::get(bytes, at, 32)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| "truncated session metadata, or a length over u32".into())
}

impl SessionInfo {
    /// Decodes a raw `hd.session` manifest payload.
    pub fn decode(data: &[u8]) -> Result<Self, String> {
        let (words, rest) = data.as_chunks::<4>();
        let words: Vec<_> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
        // The third counts the bytes of its data, and the last its relocations,
        // which only a Wasm memory has.
        let [2, epoch, _, table_len, 0] = words[..] else {
            return Err("unsupported session manifest".into());
        };
        if !rest.is_empty() {
            return Err("truncated session manifest".into());
        }
        Ok(Self { epoch, table_len })
    }

    /// Reads the `hd.session` custom section from a Wasm module.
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
}

/// A module that runs in the session, of which it keeps no Wasm bytes.
struct LinkedModule {
    module: Arc<hd_engine::Module>,
    info: SessionInfo,
    number: u32,
}

#[derive(Default)]
struct Linked {
    instances: HashMap<u32, hd_engine::Instance>,
    modules: Vec<LinkedModule>,
    epochs: u32,
    last_code: Option<Hash128>,
    table_len: u32,
    /// Completed source inputs, including every input in a rebuilt base.
    sources: Vec<(u32, String)>,
    cancelled: Option<u32>,
    /// A restore that replaced the Store failed: no instance here is in the new
    /// one. The record is as it was, for a rebuild.
    restore_failed: bool,
}

fn session_import(module: &str) -> bool {
    module.starts_with("hd:session:")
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

/// A REPL session: its host and its record. Like the `Engine` methods,
/// it runs on a thread with at least `thread_stack` of stack.
pub struct NativeSession {
    /// The store, and the input that runs or ran last.
    run: NativeInstance,
    /// The host imports of the module that runs.
    linker: Linker<Host>,
    /// The host imports `linker` defines, as (module, name).
    hosts: HashSet<(String, String)>,
    config: EngineConfig,
    /// Set by a `Stopper`; the store's epoch callback, every host call and
    /// the host's wait read it.
    flag: Arc<AtomicBool>,
    /// What its inputs asked the host, which the host tells it of.
    record: Wrapped,
    linked: Option<Linked>,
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
    /// its `End`. `None` when no new input was asked for, or an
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
    /// the program `records`, which keeps what its inputs ask the host.
    pub fn session(
        &self,
        setup: &HostSetup,
        io: HostIo,
        records: SharedStage,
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
        let record = Pipe::session(records).into_shared();
        host.recorded = Some(Arc::clone(&record));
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
            flag,
            record,
            linked: None,
        })
    }
}

impl NativeSession {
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
        let program = Program {
            says: wasm,
            code: hd_base::hash128(wasm),
            native: None,
        };
        self.run_program(&program, sources, live)
    }

    /// [`NativeSession::run`] of a module whose code hd made, with epoch checks;
    /// its key names the module.
    ///
    /// # Safety
    /// As [`crate::run_native`].
    #[allow(unsafe_code)]
    pub unsafe fn run_image(
        &mut self,
        native: &hd_run::artifact::Native,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        let program = Program {
            says: &native.metadata,
            code: native.key,
            native: Some(native),
        };
        self.run_program(&program, sources, live)
    }

    fn run_program(
        &mut self,
        program: &Program<'_>,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        let info = SessionInfo::read(program.says)?.ok_or("not a module of a linked session")?;
        let code = program.code;
        let same_code = self
            .linked
            .as_ref()
            .is_some_and(|linked| linked.last_code == Some(code));
        if info.epoch == 0 && live.is_none() && !same_code {
            let module = self.load(program, &info)?;
            if sources
                .iter()
                .all(|(number, _)| module.get_export(&format!("hd.init.{number}")).is_some())
            {
                return self.rebuild_linked(module, code, info, sources);
            }
        }
        self.run_linked(program, info, sources, live)
    }

    /// Replays historical evidence into a fresh linked base, then adopts
    /// that initialized instance. Later inputs import it without replay.
    fn rebuild_linked(
        &mut self,
        module: Arc<hd_engine::Module>,
        code: Hash128,
        info: SessionInfo,
        sources: &[(u32, &str)],
    ) -> Result<Ran, String> {
        self.linked = None;
        let (ran, instance) = self.run_record(&module, sources)?;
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
        let number = inputs.last().expect("kept input").0;
        let mut linked = Linked {
            epochs: 1,
            last_code: Some(code),
            table_len: info.table_len,
            ..Linked::default()
        };
        linked.instances.insert(0, instance);
        linked.modules.push(LinkedModule {
            module,
            info,
            number,
        });
        linked.sources = inputs;
        self.linked = Some(linked);
        Ok(ran)
    }

    fn record(&self) -> MutexGuard<'_, Pipe> {
        self.record.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The inputs of the record.
    fn recorded(&self) -> Result<Vec<Input>, String> {
        self.record().inputs().map_err(|e| e.to_string())
    }

    /// Forgets every input of the record but `inputs`, in their order.
    fn keep<'i>(&self, inputs: impl IntoIterator<Item = &'i Input>) -> Result<(), String> {
        (self
            .record()
            .keep(inputs.into_iter().map(|input| input.index)))
        .map_err(|e| e.to_string())
    }

    fn run_linked(
        &mut self,
        program: &Program<'_>,
        info: SessionInfo,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        let code = program.code;
        let mut linked = if let Some(linked) = self.linked.take() {
            linked
        } else {
            if live.is_none() {
                return Err("restoring linked storage needs its original provider session".into());
            }
            if info.epoch != 0 {
                return Err("a linked session must start with its base module".into());
            }
            Linked::default()
        };
        let result = (|| {
            if linked.restore_failed {
                return Err("the linked restore failed; rebuild it from its record".into());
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
                let restored = self.roll_back(&mut linked);
                self.run.store.data_mut().interrupt = interrupt;
                self.flag.store(false, Ordering::Relaxed);
                restored?;
                return Ok(ran);
            }
            if linked.cancelled.is_some() {
                // Keep a stop pressed while compiling the new input from
                // aborting rollback of the previous cancelled one (#3413).
                let interrupt = self.run.store.data_mut().interrupt.take();
                let restored = self.roll_back(&mut linked);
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
            let module = self.load(program, &info)?;
            let part = LinkedModule {
                module,
                info,
                number,
            };
            // A stop is for the input, not the linked module setup before
            // it. In particular, `hd.session.alloc` may call `rt:alloc`;
            // an interrupt there used to escape as an input setup error.
            // Preserve `self.flag` so a Ctrl-C pressed while compiling or
            // instantiating the input still ends it (#3413).
            let interrupt = self.run.store.data_mut().interrupt.take();
            let instantiated = self.instantiate_linked(&part, &mut linked.instances);
            self.run.store.data_mut().interrupt = interrupt;
            instantiated?;
            let instance = *linked
                .instances
                .get(&part.info.epoch)
                .ok_or("missing new session instance")?;
            (self.record().input(number, source)).map_err(|e| e.to_string())?;
            let (outcome, end, _) = self.input(instance, number)?;
            let cancelled = matches!(end, End::Stopped | End::Cancelled);
            ran.live = Some((outcome, end));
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
            linked.last_code = Some(code);
            linked.table_len = part.info.table_len;
            linked.modules.push(part);
            Ok(ran)
        })();
        self.linked = Some(linked);
        result
    }

    fn instantiate_linked(
        &mut self,
        part: &LinkedModule,
        instances: &mut HashMap<u32, hd_engine::Instance>,
    ) -> Result<(), String> {
        if part.info.epoch > 0 {
            let base = *instances.get(&0).ok_or("missing session base")?;
            let store = &mut self.run.store;
            let table = base
                .get_table(&mut *store, "hd.session.table")
                .ok_or("missing session table")?;
            let length = u64::from(part.info.table_len);
            let size = table.size(&*store);
            if size < length {
                table
                    .grow(&mut *store, length - size, hd_engine::Ref::Func(None))
                    .map_err(|e| e.to_string())?;
            }
            self.linker.allow_shadowing(true);
            for import in part.module.imports().filter(|i| session_import(i.module())) {
                let epoch: u32 = import
                    .module()
                    .strip_prefix("hd:session:")
                    .ok_or("unknown session import")?
                    .parse()
                    .map_err(|_| "bad session epoch")?;
                let value = instances
                    .get(&epoch)
                    .ok_or("missing session epoch")?
                    .get_export(&mut *store, import.name())
                    .ok_or("missing session export")?;
                self.linker
                    .define(&*store, import.module(), import.name(), value)
                    .map_err(|e| e.to_string())?;
                self.hosts
                    .insert((import.module().to_owned(), import.name().to_owned()));
            }
        }
        let instance = self.instantiate(&part.module)?;
        instances.insert(part.info.epoch, instance);
        Ok(())
    }

    /// Undoes a stopped input: a new store runs each kept input again over its record, so none calls the host.
    ///
    /// Cost: what the kept inputs took without their host calls, and an
    /// instance of each module.
    fn roll_back(&mut self, linked: &mut Linked) -> Result<(), String> {
        let recorded = self.recorded()?;
        let kept: Vec<&Input> = (recorded.iter())
            .filter(|input| !matches!(input.end, Some(End::Stopped | End::Cancelled)))
            .collect();
        linked.restore_failed = true;
        linked.instances.clear();
        self.restart()?;
        let mut inputs = kept.iter().peekable();
        let mut instances = HashMap::default();
        for part in &linked.modules {
            self.instantiate_linked(part, &mut instances)?;
            let instance = *instances
                .get(&part.info.epoch)
                .ok_or("missing replay instance")?;
            // The first module of a rebuilt session has all inputs up to its own.
            let mut last = None;
            while let Some(input) = inputs.next_if(|input| input.number <= part.number) {
                self.replay(instance, input)?;
                last = Some(input.number);
            }
            if last != Some(part.number) {
                return Err("the record of the session does not have a kept input".into());
            }
        }
        if inputs.next().is_some() {
            return Err("the record of the session has more than the kept inputs".into());
        }
        linked.instances = instances;
        self.keep(kept)?;
        linked.cancelled = None;
        linked.restore_failed = false;
        Ok(())
    }

    /// Replays the record's inputs into a new instance of `module`, skipping
    /// stopped ones; after a divergence, replays the kept ones again. The record
    /// keeps those alone.
    fn run_record(
        &mut self,
        module: &hd_engine::Module,
        sources: &[(u32, &str)],
    ) -> Result<(Ran, hd_engine::Instance), String> {
        let inputs = self.recorded()?;
        let supplied = source_index(sources);
        let mut ran = Ran::default();
        self.restart()?;
        let mut instance = self.instantiate(module)?;
        let mut kept: Vec<&Input> = Vec::new();
        for (at, input) in inputs.iter().enumerate() {
            if matches!(input.end, Some(End::Stopped | End::Cancelled)) {
                ran.skipped.push(input.number);
                continue;
            }
            let replayed = match supplied.get(&input.number).copied() {
                Some(text) if input.ran(text) => self.replay(instance, input),
                Some(_) => Err(format!(
                    "input {} is not the text the session ran",
                    input.number
                )),
                None => Err(format!("input {} is not in the session", input.number)),
            };
            if let Err(reason) = replayed {
                ran.dropped = inputs[at..].iter().map(|i| i.number).collect();
                ran.reason = Some(reason);
                break;
            }
            ran.kept.push(input.number);
            kept.push(input);
        }
        if !ran.dropped.is_empty() {
            self.restart()?;
            instance = self.instantiate(module)?;
            for input in &kept {
                self.replay(instance, input)
                    .map_err(|e| format!("the rebuild did not repeat itself: {e}"))?;
            }
        }
        self.keep(kept)?;
        Ok((ran, instance))
    }

    /// Runs `input` again from `instance`, with its host calls and wakes served
    /// from its record and its output dropped. `Err` is a divergence: it asked
    /// for what the record does not hold, or ended otherwise.
    fn replay(&mut self, instance: hd_engine::Instance, input: &Input) -> Result<(), String> {
        (self.record().replay(input.index)).map_err(|e| e.to_string())?;
        let host = self.run.store.data_mut();
        host.muted = true;
        // A stop is for the new input, the one the user sees run: it waits
        // until the replay is done.
        let interrupt = host.interrupt.take();
        let result = self.input(instance, input.number);
        let host = self.run.store.data_mut();
        host.muted = false;
        host.interrupt = interrupt;
        match result? {
            (_, _, Some(diverged)) => Err(diverged),
            _ => Ok(()),
        }
    }

    /// Runs input `number` from `instance`'s exports `hd.init.N` and
    /// `hd.poll.N`, and answers how it ended, and why it diverged from its
    /// record if it ran again. After one that did not end with status 0, it
    /// resets the instance for the next.
    fn input(
        &mut self,
        instance: hd_engine::Instance,
        number: u32,
    ) -> Result<(RunEnd, End, Option<String>), String> {
        let live = !self.record().replaying();
        // A panic or standard error of an earlier input does not hide this
        // one's internal error.
        self.run.store.data_mut().reported = false;
        self.run.halt = None;
        self.run.last_trapped = false;
        let result = self.run_entry(
            instance,
            &format!("hd.init.{number}"),
            &format!("hd.poll.{number}"),
        );
        let end = match (&result, self.run.halt) {
            (Ok(_), Some(halt)) => halt,
            (Ok(RunEnd::Exit(_)), None) if self.run.last_trapped => End::Trapped,
            (Ok(RunEnd::Exit(status)), None) => End::Exit(*status),
            (Ok(RunEnd::Panic { .. } | RunEnd::Stopped | RunEnd::Cancelled), None) => End::Trapped,
            (Ok(RunEnd::Internal(_) | RunEnd::Diverged) | Err(_), _) => End::Failed,
        };
        let diverged = (self.record().end_input(end)).map_err(|e| e.to_string())?;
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
        Ok((outcome, end, diverged))
    }

    /// Instantiates the session program, whose host imports this defines.
    /// `Err` is a module the session cannot instantiate.
    fn instantiate(&mut self, module: &hd_engine::Module) -> Result<hd_engine::Instance, String> {
        define_session(&mut self.linker, module, &mut self.hosts)?;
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

    /// Whether the session still records, which it always does: the launcher
    /// asks, for the time when a record had a cap.
    #[must_use]
    pub fn journal(&self) -> Option<()> {
        Some(())
    }

    /// Whether the record passed its cap in the last input: it has none.
    pub fn take_journal_notice(&mut self) -> bool {
        false
    }

    /// What the session recorded: a text for each input, event and end.
    #[cfg(feature = "testing")]
    pub(crate) fn told(&self) -> std::io::Result<Vec<String>> {
        self.record().told()
    }

    /// Forgets the guest inputs after a rebuild drops the entire prefix,
    /// keeping the same provider.
    pub fn clear(&mut self) -> Result<(), String> {
        self.restart()?;
        self.keep([])?;
        self.linked = None;
        Ok(())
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
    #[allow(unsafe_code)]
    fn load(
        &self,
        program: &Program<'_>,
        info: &SessionInfo,
    ) -> Result<Arc<hd_engine::Module>, String> {
        let wasm = program.says;
        let imports = hd_run::module_imports(wasm)?;
        if let Some((m, n)) = imports
            .iter()
            .find(|(m, n)| !(supported(m, n) || session_import(m)))
        {
            return Err(unsupported_message(m, n));
        }
        let shared = cache::ondemand(&self.config)?;
        if let Some(native) = program.native {
            // SAFETY: the contract of `run_image`.
            return unsafe { crate::precompiled::map(&shared.engine, native) }
                .map(Arc::new)
                .map_err(|e| format!("{e:#}"));
        }
        // Each extension names a unique epoch. Replay uses LinkedModule
        // directly, so the engine LRU would pin an extra generation after
        // Store compaction.
        if info.epoch != 0 {
            hd_engine::Module::new(&shared.engine, wasm).map(Arc::new)
        } else {
            shared.cache.get_or_compile(&shared.engine, wasm)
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

    /// Replaces the store with a new one over the same host.
    fn restart(&mut self) -> Result<(), String> {
        let engine = Arc::clone(self.run.engine());
        let mut host = std::mem::replace(self.run.store.data_mut(), Host::placeholder());
        host.restart();
        // A session's engine has epoch checks (`NativeEngine::session`).
        let store = new_store(&engine, host, true).map_err(|e| match e {
            StartError::Refused(m) | StartError::Engine(m) => m,
        })?;
        let mut run = NativeInstance::stopped(store, Arc::clone(&engine));
        run.close_on_end = false;
        self.run = run;
        self.linker = Linker::new(&engine);
        self.hosts.clear();
        self.record().relink();
        Ok(())
    }
}
