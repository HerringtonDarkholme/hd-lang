//! The session of a REPL (spec `cli.repl.*`, docs/compiler/live-execution.md)
//! for the program `hd`, whose commands and rules say what to build and run
//! (`selfhost/src/command/session.hd` has the jobs): the loaded source sets,
//! opaque session delta blobs, inputs, and the engine session in this process,
//! which holds the record of their host calls. On Node that session is a
//! process of the program `hd`.
//!
//! A session has a thread, with the stack a guest needs, that does one job at a
//! time. On a terminal Ctrl-C interrupts the input that runs through the
//! session's [`hd_host::Stopper`]: an input that computes is stopped
//! (`cli.repl.stop`), and one that waits on the host is cancelled at once,
//! running its `defer` suites (`cli.repl.cancel`). The session picks which by
//! the input's state.
//!
//! Each input `N` builds as `repl#N` with `Goal::ReplInput` through
//! `DriverHost` (`run_raw`), importing completed inputs through opaque
//! session delta blobs (`selfhost/src/driver/session.hd`).

use std::collections::BTreeMap;
#[cfg(feature = "native")]
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use hd_base::wire::{Reader, Writer};
use hd_driver::WasmTarget;
use hd_driver::command::CommandRun;
use hd_driver::host::RawDriverOut;
use hd_project::SourceSet;
#[cfg(feature = "native")]
use hd_run::{RunEnd, artifact::Image, journal::End};

#[cfg(feature = "native")]
use crate::asked::talk::Talk;
use crate::asked::{self, flag, number, target};
use crate::disk::DiskSources;
use crate::engine::EngineKind;
#[cfg(feature = "native")]
use crate::engine::{Session, Stop};
use crate::lock;
#[cfg(feature = "native")]
use crate::prompt::Prompt;

/// Ctrl-C reaches the process as SIGINT only while an input compiles or runs:
/// at the prompt the line editor reads it as a key. The handler stops or
/// cancels the input and never ends the process; any stale stop is cleared
/// when the session takes the next line at the prompt (#3413).
#[cfg(feature = "native")]
fn on_interrupt(stopper: Arc<dyn Stop>) -> Box<dyn std::any::Any + Send> {
    let kinds = [hd_run::signals::Kind::Interrupt];
    match hd_run::signals::fallback(&kinds, move |_| stopper.stop()) {
        Ok(subscription) => Box::new(subscription),
        Err(error) => {
            eprintln!("warning: Ctrl-C cannot stop an input: {error}");
            Box::new(())
        }
    }
}

/// The session of one run of the program `hd`, and the terminal's editor.
#[derive(Default)]
pub(crate) struct Desk {
    running: Mutex<Option<Running>>,
    #[cfg(feature = "native")]
    prompt: Prompt,
    /// What the guests that run here ask the program.
    #[cfg(feature = "native")]
    pub(crate) talk: Arc<Talk>,
}

/// A job, and where its answer goes: none to the one that ends the session.
type Asked = (Job, mpsc::Sender<Result<Option<Vec<u8>>, String>>);

/// A job of the program `hd`.
pub(crate) enum Job {
    /// To keep the inputs of a session, and to build and run them
    /// (`selfhost/src/command/session.hd`).
    Session(Vec<u8>),
    /// To run what the program has built itself
    /// (`selfhost/src/unified/repl_desk.hd`).
    #[cfg(feature = "native")]
    Guest(Vec<u8>),
}

struct Running {
    jobs: mpsc::Sender<Asked>,
    thread: JoinHandle<()>,
    #[cfg(feature = "native")]
    stopper: Option<Arc<dyn Stop>>,
}

impl Desk {
    /// Has the terminal's editor go on (`Launcher.prompt!`).
    #[cfg(feature = "native")]
    pub(crate) fn prompt(&self, said: Vec<u8>) -> Result<Vec<u8>, String> {
        // Clear any stop left over while idle or from a failed compile before
        // taking a new line; once Enter leaves raw mode, a Ctrl-C pressed
        // while the line compiles stays set until the input runs (#3413).
        if said.first() == Some(&0)
            && let Some(running) = lock(&self.running).as_ref()
            && let Some(stopper) = &running.stopper
        {
            stopper.clear();
        }
        self.prompt.answer(said)
    }

    /// Starts a session on `kind` over the source sets `set_ids` (empty outside
    /// any package).
    #[cfg_attr(
        not(feature = "native"),
        expect(
            unused_variables,
            reason = "only an engine in this process has a terminal's session"
        )
    )]
    pub(crate) fn open(
        &self,
        kind: EngineKind,
        terminal: bool,
        set_ids: &[usize],
    ) -> Result<Vec<u8>, String> {
        let cwd = std::env::current_dir().map_err(|e| format!("the working directory: {e}"))?;
        let (root, deps) = load_sets(set_ids, &cwd)?;
        let (jobs, asked) = mpsc::channel::<Asked>();
        #[cfg(feature = "native")]
        let (start, started) = mpsc::channel::<Result<Option<Arc<dyn Stop>>, String>>();
        #[cfg(feature = "native")]
        let records = Arc::new(Mutex::new(self.talk.stage()));
        #[cfg(not(feature = "native"))]
        let (start, started) = mpsc::channel::<Result<(), String>>();
        // The session has a store of its own, and one of them at a time writes
        // the record of the run.
        crate::join_publishing();
        let thread = std::thread::Builder::new()
            .name("hd-repl".into())
            .stack_size(kind.worker_stack().unwrap_or(8 * 1024 * 1024))
            // cost: one thread for each session.
            .spawn(move || {
                let mut shell = Shell::new(cwd, root, deps);
                #[cfg(feature = "native")]
                match crate::engine::session(kind, records) {
                    Ok(session) => shell.session = session,
                    Err(e) => {
                        let _ = start.send(Err(e));
                        return;
                    }
                }
                #[cfg(feature = "native")]
                let stopper = shell.session.as_ref().map(|session| session.stopper());
                #[cfg(feature = "native")]
                let _stops = stopper
                    .as_ref()
                    .filter(|_| terminal)
                    .map(|stopper| on_interrupt(stopper.clone()));
                #[cfg(feature = "native")]
                let _ = start.send(Ok(stopper));
                #[cfg(not(feature = "native"))]
                let _ = start.send(Ok(()));
                for (job, answer) in asked {
                    let answered = match &job {
                        Job::Session(job) => shell.answer(job),
                        #[cfg(feature = "native")]
                        Job::Guest(job) => shell.guest(job),
                    };
                    if answer.send(answered).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("the session thread: {e}"))?;
        #[cfg(feature = "native")]
        let stopper = (started.recv()).map_err(|_| "the session thread ended".to_owned())??;
        #[cfg(not(feature = "native"))]
        (started.recv()).map_err(|_| "the session thread ended".to_owned())??;
        *lock(&self.running) = Some(Running {
            jobs,
            thread,
            #[cfg(feature = "native")]
            stopper,
        });
        Ok(Vec::new())
    }

    /// The answer to a job of the session, which `close` ends.
    pub(crate) fn answer(&self, job: Job) -> Result<Vec<u8>, String> {
        let ended = || "the session ended".to_owned();
        let answer = {
            let running = lock(&self.running);
            let (send, answer) = mpsc::channel();
            let running = running.as_ref().ok_or_else(ended)?;
            running.jobs.send((job, send)).map_err(|_| ended())?;
            answer
        };
        let answer = answer.recv().map_err(|_| ended())??;
        if answer.is_none() {
            // The thread ends once nothing can send it a job.
            if let Some(Running { jobs, thread, .. }) = lock(&self.running).take() {
                drop(jobs);
                let _ = thread.join();
            }
        }
        Ok(answer.unwrap_or_default())
    }
}

fn load_sets(set_ids: &[usize], cwd: &Path) -> Result<(DiskSources, Vec<DiskSources>), String> {
    let Some((&root_id, dep_ids)) = set_ids.split_first() else {
        return Ok((DiskSources::empty(cwd), Vec::new()));
    };
    let kept = asked::build::kept();
    let root = (*kept.set(root_id)?).clone();
    let mut deps = Vec::with_capacity(dep_ids.len());
    for &id in dep_ids {
        let mut dep = (*kept.set(id)?).clone();
        dep.retain(|p| hd_project::role_of(p) == hd_project::Role::Lib);
        deps.push(dep);
    }
    Ok((root, deps))
}

/// Last `ask` run's `(module -> file)` table and open line text for `source`.
struct AskedFiles {
    overlay_file: String,
    overlay_text: String,
    modules: Vec<(String, String)>,
}

/// A compiled REPL input module and its pending opaque session delta blob.
struct BuiltInput {
    wasm: Vec<u8>,
    delta: Option<Arc<[u8]>>,
}

/// What the session thread does for the program: the engine's session, which
/// holds the journal, and raw `DriverHost` compilation over opaque delta blobs.
struct Shell {
    /// None on Node, whose session is the program's
    /// (`selfhost/src/command/node_session.hd`).
    #[cfg(feature = "native")]
    session: Option<Box<dyn Session>>,
    /// Where the session started, which `:reload` loads its scope from.
    cwd: PathBuf,
    root: DiskSources,
    deps: Vec<DiskSources>,
    store: hd_cache::packed::Store,
    /// Committed opaque session delta blobs owned by `selfhost/src/driver/session.hd`.
    deltas: Vec<Arc<[u8]>>,
    /// The text of each input that the program keeps, by number; each one's file
    /// is among `root`'s synthetic sources.
    inputs: BTreeMap<u32, String>,
    /// The last build's program, and its pending opaque delta blob.
    built: Option<BuiltInput>,
    /// The last run about a name.
    asked: Option<AskedFiles>,
}

impl Shell {
    fn new(cwd: PathBuf, root: DiskSources, deps: Vec<DiskSources>) -> Shell {
        Shell {
            #[cfg(feature = "native")]
            session: None,
            cwd,
            root,
            deps,
            store: crate::disk_store(),
            deltas: Vec::new(),
            inputs: BTreeMap::new(),
            built: None,
            asked: None,
        }
    }

    /// The answer to a job of the session; `close` has none.
    fn answer(&mut self, job: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let mut r = Reader::new(job);
        let joined = r.u8();
        let dropped = numbers(&mut r);
        let kept: Vec<_> = (0..r.count()).map(|_| (r.u32(), r.str())).collect();
        let kind = r.str();
        if joined != 0 {
            self.commit(joined == 2);
        }
        for number in dropped {
            self.inputs.remove(&number);
            self.root.remove_synthetic(&hd_project::repl_file(number));
        }
        for (number, text) in kept {
            self.keep(number, text);
        }
        let mut out = Writer::default();
        match kind {
            "build" => {
                let (afresh, target, cmd_job) = (flag(&mut r), target(&mut r)?, r.blob());
                out.bytes = self.build(afresh, target, cmd_job)?;
            }
            "program" => {
                let built = self.built.as_ref().ok_or("nothing is built")?;
                let path = r.str();
                // cost: the program's bytes, once.
                std::fs::write(path, &built.wasm).map_err(|e| format!("{path}: {e}"))?;
            }
            #[cfg(feature = "native")]
            "run" => {
                let (live, before) = (numbers(&mut r).pop(), numbers(&mut r).pop());
                let built = self.built.as_ref().ok_or("nothing is built")?;
                let sources: Vec<(u32, &str)> = (self.inputs.iter())
                    .filter(|(n, _)| before.is_none_or(|before| **n < before))
                    .map(|(n, text)| (*n, text.as_str()))
                    .collect();
                let session = self.session.as_mut().ok_or(ON_NODE)?;
                let module = Image::Linked(&built.wasm);
                run(&mut **session, module, &sources, live, &mut out);
            }
            #[cfg(feature = "native")]
            "clear" => {
                let session = self.session.as_mut().ok_or(ON_NODE)?;
                session.clear()?;
                put_state(&mut **session, &mut out);
            }
            "load" => {
                let set_ids: Vec<usize> = (0..r.count()).map(|_| number(&mut r)).collect();
                self.load(&set_ids)?;
            }
            "ask" => {
                let (file, line) = (r.str(), r.str());
                let (target, cmd_job) = (target(&mut r)?, r.blob());
                out.bytes = self.ask(file, line, target, cmd_job)?;
            }
            "source" => {
                let module = r.str();
                let found = self.source_text(module);
                out.u8(found.is_some().into());
                if let Some(text) = found {
                    out.str(&text);
                }
            }
            "close" => {}
            _ => return Err(format!("a session has no job `{kind}`")),
        }
        if r.ok() && r.at_end() {
            return Ok((kind != "close").then_some(out.bytes));
        }
        Err("a malformed job for the session".to_owned())
    }

    /// The answer to a job about inputs that the program built; `close` has
    /// none.
    #[cfg(feature = "native")]
    fn guest(&mut self, job: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let session = self.session.as_mut().ok_or(ON_NODE)?;
        let mut r = Reader::new(job);
        let mut out = Writer::default();
        match r.str() {
            "run" => {
                let live = numbers(&mut r).pop();
                let sources: Vec<(u32, &str)> =
                    (0..r.count()).map(|_| (r.u32(), r.str())).collect();
                let native = asked::build::image(&mut r)?;
                asked::whole(&r)?;
                run(
                    &mut **session,
                    Image::Native(&native),
                    &sources,
                    live,
                    &mut out,
                );
            }
            "clear" => {
                asked::whole(&r)?;
                session.clear()?;
                put_state(&mut **session, &mut out);
            }
            "close" => return asked::whole(&r).map(|()| None),
            kind => return Err(format!("a session has no guest's job `{kind}`")),
        }
        Ok(Some(out.bytes))
    }

    /// Puts input `number` among the session's sources.
    fn keep(&mut self, number: u32, text: &str) {
        self.root
            .add_synthetic(&hd_project::repl_file(number), text);
        self.inputs.insert(number, text.to_owned());
    }

    /// Commits the last build's opaque delta blob beside earlier ones, or
    /// replaces them when `afresh`.
    fn commit(&mut self, afresh: bool) {
        if afresh {
            self.deltas.clear();
        }
        if let Some(delta) = self.built.as_mut().and_then(|b| b.delta.take()) {
            self.deltas.push(delta);
        }
    }

    /// Runs `cmd_job` over `[root, deps..., std, root, deps...]` with `deltas`.
    fn run_driver(
        &self,
        root: &DiskSources,
        target: WasmTarget,
        deltas: &[Arc<[u8]>],
        cmd_job: &[u8],
    ) -> Result<RawDriverOut, String> {
        let std = crate::stdlib::library()?;
        let package = crate::stdlib::package()?;
        let mut sets: Vec<&dyn SourceSet> = Vec::with_capacity(2 * (1 + self.deps.len()) + 1);
        let mut listed = Vec::with_capacity(sets.capacity());
        sets.push(root);
        listed.push(root.list());
        for d in &self.deps {
            sets.push(d);
            listed.push(d.list());
        }
        sets.push(std);
        listed.push(package.listed.clone());
        sets.push(root);
        listed.push(root.list());
        for d in &self.deps {
            sets.push(d);
            listed.push(d.list());
        }
        let run = CommandRun {
            std: package,
            sets,
            listed,
            target,
            deltas,
            positions: false,
            job: cmd_job,
        };
        asked::run(run, &self.store)
    }

    /// Builds a REPL input via `DriverHost` (`CMD_REPL_BUILD`), storing the
    /// built Wasm and opaque session delta blob from `BlobArena`.
    fn build(
        &mut self,
        afresh: bool,
        target: WasmTarget,
        cmd_job: &[u8],
    ) -> Result<Vec<u8>, String> {
        let deltas: &[Arc<[u8]>] = if afresh { &[] } else { &self.deltas };
        let out = self.run_driver(&self.root, target, deltas, cmd_job)?;
        // A session that is killed leaves what its inputs took to compile.
        self.store.publish();
        self.built = None;
        let mut r = Reader::new(&out.reply);
        if !flag(&mut r) {
            return Ok(out.reply);
        }
        let (wasm, delta) = (r.u32(), r.u32());
        self.built = Some(BuiltInput {
            wasm: out.blobs.read(wasm)?,
            delta: (delta != 0)
                .then(|| out.blobs.read_arc(delta))
                .transpose()?,
        });
        let mut answer = vec![1];
        answer.extend_from_slice(r.rest());
        Ok(answer)
    }

    /// Puts the session over its reloaded package source sets.
    fn load(&mut self, set_ids: &[usize]) -> Result<(), String> {
        let (mut root, deps) = load_sets(set_ids, &self.cwd)?;
        for (n, text) in &self.inputs {
            root.add_synthetic(&hd_project::repl_file(*n), text);
        }
        self.root = root;
        self.deps = deps;
        Ok(())
    }

    /// The front stage's answer about a REPL line via `DriverHost` (`CMD_IDE_ANALYZE`).
    fn ask(
        &mut self,
        file: &str,
        line: &str,
        target: WasmTarget,
        cmd_job: &[u8],
    ) -> Result<Vec<u8>, String> {
        let mut overlaid = self.root.clone();
        overlaid.set_bytes(file, line.as_bytes());
        let out = self.run_driver(&overlaid, target, &self.deltas, cmd_job)?;
        let mut r = Reader::new(&out.reply);
        if !flag(&mut r) {
            return Ok(out.reply);
        }
        let _editor = r.blob();
        let modules = (0..r.count())
            .map(|_| (r.str().to_owned(), r.str().to_owned()))
            .collect();
        asked::whole(&r)?;
        self.asked = Some(AskedFiles {
            overlay_file: file.to_owned(),
            overlay_text: line.to_owned(),
            modules,
        });
        Ok(out.reply)
    }

    fn source_text(&self, module: &str) -> Option<String> {
        let asked = self.asked.as_ref()?;
        let file = &asked.modules.iter().find(|(m, _)| m == module)?.1;
        if file == &asked.overlay_file {
            return Some(asked.overlay_text.clone());
        }
        if let Some(rest) = file.strip_prefix("<std>/") {
            let std = crate::stdlib::library().ok()?;
            return std
                .read(rest)
                .map(|b| String::from_utf8_lossy(&b).into_owned());
        }
        if let Some(bytes) = self.root.read(file) {
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
        if let Some(rest) = file.strip_prefix('<').and_then(|s| s.split_once(">/")) {
            for dep in &self.deps {
                if let Some(bytes) = dep.read(rest.1) {
                    return Some(String::from_utf8_lossy(&bytes).into_owned());
                }
            }
        }
        None
    }
}

#[cfg(feature = "native")]
const ON_NODE: &str = "internal: the session runs on Node";

/// Replays `sources` in `module`, the program of the last input, and then runs
/// input `live`; into `out` what it did, and the state of the record.
#[cfg(feature = "native")]
fn run(
    session: &mut dyn Session,
    module: Image<'_>,
    sources: &[(u32, &str)],
    live: Option<u32>,
    out: &mut Writer,
) {
    match session.run(module, sources, live) {
        Ok(ran) => {
            out.u8(1);
            put_ran(out, ran);
        }
        Err(why) => {
            out.u8(0);
            out.str(&why);
        }
    }
    put_state(session, out);
    // The input's output that ends without a line ending shows before the next
    // prompt.
    let _ = std::io::stdout().flush();
}

/// Whether the record of host calls has room, and whether it became full since
/// this was asked last.
#[cfg(feature = "native")]
fn put_state(session: &mut dyn Session, out: &mut Writer) {
    out.u8(session.recording().into());
    out.u8(session.take_journal_notice().into());
}

fn numbers(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

/// What a run did, as `read_ran` of `session.hd` reads it.
#[cfg(feature = "native")]
fn put_ran(out: &mut Writer, ran: hd_host::Ran) {
    out.u32(u32::try_from(ran.kept.len()).unwrap_or(u32::MAX));
    for list in [&ran.skipped, &ran.dropped] {
        out.len_of(list);
        for n in list {
            out.u32(*n);
        }
    }
    out.str(ran.reason.as_deref().unwrap_or_default());
    let Some((outcome, end)) = ran.live else {
        return out.u8(0);
    };
    out.u8(match end {
        End::Exit(0) => 1,
        End::Exit(_) | End::Trapped | End::Failed => 2,
        End::Stopped => 3,
        End::Cancelled => 4,
    });
    out.str(match &outcome {
        RunEnd::Internal(why) => why,
        _ => "",
    });
}
