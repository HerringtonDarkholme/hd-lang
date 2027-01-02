//! A program of `selfhost/` that answers jobs, on hd's own engine: the host
//! bindings' generators, the ABI model's writer and the engine of a durable run,
//! which tests in Rust ask. `hd` has all of these in its own program.
//!
//! A program declares one root `@host` trait whose methods are, by name:
//!
//! ```text
//! ask(&mut self, request: &List[u8]) -> usize
//! answer(&mut self, into: &mut List[u8]) -> void
//! bytes(&mut self, tag: u32, column: &List[u8]) -> void
//! ```
//!
//! `ask` lends a request and returns its answer's length; the program makes a
//! list of that length, and `answer` fills it. `bytes` gives a column of what the
//! job makes. The request `next` ends the job before it and asks for another,
//! which is its answer, so the instance waits inside a host call between jobs; an
//! empty job ends it. A contract lists only the methods that a program calls.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_host::SendBindings;
use hd_host::native::{Answer, Borrowed, Dispatch, Dispatched, Failure, Handles, HostError, wire};
use hd_host_abi::c::{Num, Param};
use hd_host_abi::schema::{Contract, Interface, Value};

/// What a job gave, by column tag less one.
pub type Columns = [Option<Vec<u8>>; 2];

/// Keeps `column` as the one of `tag`, if the program may give it.
fn put(given: &mut Result<Columns, String>, tag: u32, column: &[u8]) {
    let Ok(columns) = given else { return };
    let at = usize::try_from(tag).ok().and_then(|tag| tag.checked_sub(1));
    match at.and_then(|at| columns.get_mut(at)) {
        Some(place @ None) => *place = Some(column.to_vec()),
        _ => *given = Err(format!("the stage gave column {tag} twice, or has none")),
    }
}

/// The checkout's program `name`, which waits for its first job.
///
/// Its image is in the system's temporary folder, under the name of what made it,
/// so the processes of a run of the tests share it.
///
/// # Errors
/// The program is missing, or the engine cannot start it.
///
/// cost: one native compile for each build of the program, one load of it a
/// process, and one start.
pub fn start(name: &'static str) -> Result<Running, String> {
    static LOADED: Mutex<Vec<(&str, &FrontStage)>> = Mutex::new(Vec::new());
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, stage)) = loaded.iter().find(|(of, _)| *of == name) {
        return stage.start();
    }
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let wasm = hd_program::Programs::dev()?.read(name)?;
    let stage = load(name, &hd_host::kept_stage(&dir, name, &wasm)?)?;
    let stage: &FrontStage = Box::leak(Box::new(FrontStage::new(name, stage)?));
    loaded.push((name, stage));
    stage.start()
}

#[allow(unsafe_code)]
fn load(name: &str, path: &Path) -> Result<hd_host::Stage, String> {
    let native = hd_run::artifact::Native::open(path)?;
    // SAFETY: `kept_stage` made this image, and publishes a new file for every
    // build: it never rewrites a mapped one.
    unsafe { hd_host::Stage::load(name, &native) }
}

/// What one of the stage trait's methods does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Bytes,
    Ask,
    Answer,
}

impl Op {
    /// The method `name` of the stage trait, and its parameters.
    fn named(name: &str) -> Option<(Op, Vec<Value>)> {
        let lent = |mutable| {
            Value::Lent(Param::List {
                num: Num::U8,
                mutable,
            })
        };
        let tag = || Value::Int {
            bits: 32,
            signed: false,
        };
        Some(match name {
            "bytes" => (Op::Bytes, vec![tag(), lent(false)]),
            "ask" => (Op::Ask, vec![lent(false)]),
            "answer" => (Op::Answer, vec![lent(true)]),
            _ => return None,
        })
    }
}

/// The stage's root trait, as its contract has it, and what each of its
/// methods does, by method index. Made once per stage, when it loads;
/// cost: O(the contract).
struct Ops {
    /// The contract, identity and import module an instance's
    /// registration names, each kept for the process, as the loaded stage is: one
    /// allocation each per stage.
    contract: &'static [u8],
    identity: &'static str,
    module: &'static str,
    /// Each method's op, by index.
    methods: Vec<Op>,
}

impl Ops {
    /// The ops of `contract`'s one root trait, or why the stage cannot be
    /// served: no root trait or more than one, a handle trait, or a
    /// method this provider does not know.
    fn of(name: &str, contract: Option<&Contract>) -> Result<Ops, String> {
        let interfaces = contract.map_or(&[][..], |c| &c.interfaces[..]);
        let [root]: &[Interface] = interfaces else {
            return Err(format!(
                "the `{name}` stage declares {} package host traits; it takes one, the compiler's",
                interfaces.len()
            ));
        };
        if root.handle {
            return Err(format!(
                "the `{name}` stage's host trait is a handle trait; the compiler's is a root trait"
            ));
        }
        let mut methods = Vec::with_capacity(root.methods.len());
        for m in &root.methods {
            let Some((op, params)) = Op::named(&m.member) else {
                return Err(format!(
                    "the `{name}` stage's host trait has method `{}`, which the compiler does not provide",
                    m.member
                ));
            };
            let result = match op {
                Op::Ask => matches!(m.result, Value::Int { signed: false, .. }),
                _ => m.result == Value::Void,
            };
            if !result || m.suspends || !m.params.iter().map(|p| &p.value).eq(&params) {
                return Err(format!(
                    "the `{name}` stage's host method `{}` differs from the compiler's",
                    m.member
                ));
            }
            methods.push(op);
        }
        let encoded = contract.map_or_else(Vec::new, Contract::encode);
        Ok(Ops {
            contract: Box::leak(encoded.into_boxed_slice()),
            identity: Box::leak(root.identity.to_string().into_boxed_str()),
            module: Box::leak(root.module.clone().into_boxed_str()),
            methods,
        })
    }

    /// The op of method `method`.
    fn op(&self, method: usize) -> Option<Op> {
        self.methods.get(method).copied()
    }

    /// An instance's registration: `provider` serves the stage's trait
    /// through `dispatch`.
    fn bindings<P: Send + 'static>(&self, provider: P, dispatch: Dispatch) -> SendBindings {
        SendBindings::new(
            self.contract,
            (self.identity, self.module),
            provider,
            dispatch,
        )
    }
}

/// How the thread that runs a job answers what the job asks.
type Serve = dyn FnMut(&[u8]) -> Vec<u8>;

/// The running job's [`Serve`], borrowed for the job ([`Running::run`]).
struct Lent(*mut Serve);

// SAFETY: only the job that lent it uses it, on its thread, and it is taken
// back before that job's call returns.
#[allow(unsafe_code)]
unsafe impl Send for Lent {}

/// What an instance's provider and its [`Running`] share.
#[derive(Default)]
struct State {
    /// The job the instance has not taken yet; an empty one ends it.
    next: Option<Vec<u8>>,
    serve: Option<Lent>,
    /// The last request's answer, until `answer` takes it.
    held: Vec<u8>,
    /// The running job's columns, or why one was refused.
    given: Option<Result<Columns, String>>,
}

/// The provider of one instance. Whoever resumes the instance holds the
/// other end and runs it, so the lock is never waited for.
struct FrontCall {
    ops: Arc<Ops>,
    state: Arc<Mutex<State>>,
}

fn locked(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    /// The answer to `request`, or none for `next` while there is no job.
    fn ask(&mut self, request: &[u8]) -> Result<Option<Vec<u8>>, String> {
        if request == b"next" {
            return Ok(self.next.take());
        }
        let Some(Lent(serve)) = &self.serve else {
            return Err("the stage asked with no job".to_owned());
        };
        // SAFETY: `Running::run`, lower on this thread's stacks, lent it and
        // waits for this call; the state's lock leaves this its only use.
        #[allow(unsafe_code)]
        Ok(Some(unsafe { (**serve)(request) }))
    }

    /// Fills `into` with the held answer. cost: one copy.
    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        if into.len() != self.held.len() {
            return Err(format!(
                "the stage's list holds {} bytes; the answer has {}",
                into.len(),
                self.held.len()
            ));
        }
        into.copy_from_slice(&self.held);
        self.held = Vec::new();
        Ok(())
    }

    /// Takes column `tag` of the running job. cost: one copy.
    fn give(&mut self, tag: u32, column: &[u8]) {
        if let Some(given) = &mut self.given {
            put(given, tag, column);
        }
    }

    /// Serves method `method` of the stage trait. cost: one copy of the
    /// list the call lends, and the driver's answer to a request.
    fn serve(
        &mut self,
        ops: &Ops,
        method: usize,
        args: &[u8],
        borrowed: &mut Borrowed<'_>,
    ) -> Dispatched {
        let Some(op) = ops.op(method) else {
            return Err(wire::unknown_method(method).into());
        };
        let threw = Failure::Threw;
        let refuse = |why: String| Failure::Threw(HostError(why));
        let d = &mut wire::Decoder::new(args);
        let mut reply = Vec::new();
        match op {
            Op::Ask => {
                let request = borrowed.slice::<u8>(0).map_err(threw)?;
                let Some(answer) = self.ask(request).map_err(refuse)? else {
                    return Ok(Answer::Later);
                };
                self.held = answer;
                let mut handles = Handles::default();
                let mut e = wire::Encoder::new(&mut handles);
                e.unsigned(self.held.len() as u64);
                reply = e.into_bytes();
            }
            Op::Answer => {
                let into = borrowed.slice_mut::<u8>(0).map_err(threw)?;
                self.answer(into).map_err(refuse)?;
            }
            Op::Bytes => {
                let column = borrowed.slice::<u8>(0).map_err(threw)?;
                self.give(d.unsigned().map_err(threw)?, column);
            }
        }
        d.finish().map_err(threw)?;
        Ok(Answer::Ready(reply))
    }
}

/// The dispatch of the stage trait: [`State::serve`].
fn dispatch(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    let call = wire::provider::<FrontCall>(provider)?;
    locked(&call.state).serve(&call.ops, method, args, borrowed)
}

/// A loaded stage that takes jobs, and the ops of its trait.
struct FrontStage {
    stage: hd_host::Stage,
    ops: Arc<Ops>,
}

impl FrontStage {
    fn new(name: &str, stage: hd_host::Stage) -> Result<FrontStage, String> {
        let ops = Arc::new(Ops::of(name, stage.contract())?);
        Ok(FrontStage { stage, ops })
    }

    /// Starts an instance, which waits for its first job.
    fn start(&self) -> Result<Running, String> {
        let state = Arc::default();
        let call = FrontCall {
            ops: Arc::clone(&self.ops),
            state: Arc::clone(&state),
        };
        let instance = self.stage.start(self.ops.bindings(call, dispatch))?;
        Running::new(instance, state)
    }
}

const ENDED: &str = "the stage ended before its jobs did";

/// An instance that takes jobs. Dropping it ends the instance and frees its
/// heap.
pub struct Running {
    /// Gone once the stage ended or failed.
    instance: Option<hd_host::Resident>,
    state: Arc<Mutex<State>>,
    /// Why there is no instance: what ended it.
    failed: String,
}

impl Running {
    /// `instance`, once it waits for its first job.
    fn new(mut instance: hd_host::Resident, state: Arc<Mutex<State>>) -> Result<Running, String> {
        if !instance.resume()? {
            return Err(ENDED.to_owned());
        }
        Ok(Running {
            instance: Some(instance),
            state,
            failed: String::new(),
        })
    }
}

impl Running {
    /// What the program gives in column 1 for `job`, or its reason in column 2.
    /// `serve` answers each request that it makes, on this thread.
    ///
    /// # Errors
    /// The program gave a reason, or failed, now or in an earlier job.
    ///
    /// cost: the program's work, and one copy of the job, of each request and
    /// answer, and of each column.
    pub fn answer(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        match self.run(job, serve)? {
            [Some(text), _] => Ok(text),
            [None, Some(why)] => Err(String::from_utf8_lossy(&why).into_owned()),
            [None, None] => Err("the stage gave no column".to_owned()),
        }
    }

    fn run(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Columns, String> {
        // Out of its place while it runs, so one that panics is gone.
        let Some(mut instance) = self.instance.take() else {
            return Err(self.failed.clone());
        };
        // SAFETY: only the lifetime changes. The instance alone uses it,
        // which runs in `resume` below, and it is taken back after; a panic
        // through here drops the instance.
        #[allow(unsafe_code)]
        let lent = Lent(unsafe {
            std::mem::transmute::<&mut (dyn FnMut(&[u8]) -> Vec<u8> + '_), &mut Serve>(serve)
        });
        {
            let mut state = locked(&self.state);
            state.next = Some(job);
            state.given = Some(Ok(Columns::default()));
            state.serve = Some(lent);
        }
        let ran = instance.resume();
        let given = {
            let mut state = locked(&self.state);
            state.serve = None;
            state.given.take()
        };
        self.failed = match (ran, given) {
            (Ok(true), Some(given)) => {
                self.instance = Some(instance);
                return given;
            }
            (Err(why), _) => why,
            _ => ENDED.to_owned(),
        };
        Err(self.failed.clone())
    }
}

/// A length, seven bits a byte, low bits first.
fn number(job: &mut Vec<u8>, value: usize) {
    hd_base::leb::put(job, value as u64);
}

/// A length and that many bytes.
fn block(job: &mut Vec<u8>, bytes: &[u8]) {
    number(job, bytes.len());
    job.extend_from_slice(bytes);
}

/// The text that the host bindings' generators make for `job`
/// (`selfhost/src/host_abi/jobs.hd`). Each call starts them again.
fn binding(job: Vec<u8>) -> Result<String, String> {
    let text = start("host_abi")?.answer(job, &mut |_| Vec::new())?;
    String::from_utf8(text).map_err(|e| format!("the `host_abi` stage: {e}"))
}

/// The JavaScript glue of the encoded `contract`, with the encoded C tables of its
/// C-bound traits; empty for a contract with no traits.
///
/// # Errors
/// The contract or the tables are malformed.
pub fn javascript(contract: &[u8], tables: &[u8]) -> Result<String, String> {
    let mut job = vec![1];
    block(&mut job, contract);
    block(&mut job, tables);
    binding(job)
}

/// The Rust companion (`cli.host.package.native-artifact-companion`) of the
/// encoded package host `contract`, as `hd build` writes it.
///
/// # Errors
/// The contract is malformed, or Rust cannot name what it holds.
pub fn native_companion(contract: &[u8]) -> Result<String, String> {
    let mut job = vec![2];
    block(&mut job, contract);
    binding(job)
}

/// The C header of `package`, whose C-bound `traits` are each a path and its
/// library, and whose encoded `tables` are in that order.
///
/// # Errors
/// The tables are malformed.
pub fn c_header(package: &str, traits: &[(&str, &str)], tables: &[u8]) -> Result<String, String> {
    let mut job = vec![3];
    block(&mut job, package.as_bytes());
    number(&mut job, traits.len());
    for (path, library) in traits {
        block(&mut job, path.as_bytes());
        block(&mut job, library.as_bytes());
    }
    block(&mut job, tables);
    binding(job)
}

/// The files that the ABI model's program writes for `sources`, each a path
/// and its text (`selfhost/src/bin/abi_model_stage.hd`).
///
/// # Errors
/// The host call table does not fit the sources.
///
/// # Panics
/// The program gives something else.
pub fn abi_model(sources: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut job = Vec::new();
    number(&mut job, sources.len());
    for (path, text) in sources {
        block(&mut job, path.as_bytes());
        block(&mut job, text.as_bytes());
    }
    let answered = start("abi_model")?.answer(job, &mut |_| Vec::new())?;
    let mut rest = &answered[..];
    let length = |rest: &mut &[u8]| {
        usize::try_from(hd_base::leb::take(rest, 32).expect("a whole length")).expect("fits")
    };
    let count = length(&mut rest);
    let mut text = || {
        let bytes = length(&mut rest);
        let (text, after) = rest.split_at(bytes);
        rest = after;
        String::from_utf8(text.to_vec()).expect("the program writes UTF-8")
    };
    Ok((0..count).map(|_| (text(), text())).collect())
}
