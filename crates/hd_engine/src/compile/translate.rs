//! The compiler's stage that makes QBE's input of a program, itself a program in
//! hd (`selfhost/src/qbe`), and what runs it: this engine. Its own code is made
//! of what it said of itself (`selfhost/src/bin/qbe_files.hd`).

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use wasmparser::{
    BinaryReader, FuncToValidate, FuncValidatorAllocations, FunctionBody, ValidatorResources,
};

use super::LOW;
use super::meta::bad;
use super::units::{Asks, Unit};
use crate::{
    Caller, Config, Engine, Error, Extern, InstancePre, Linker, Module, Result, Store, Val,
};

/// Some functions that follow one another.
#[derive(Default)]
pub struct Part {
    /// How many bytes their bodies are.
    pub size: usize,
    /// The checks of each, and where its body is.
    pub checks: Vec<(FuncToValidate<ValidatorResources>, Range<usize>)>,
}

/// A module and the parts of its functions, which threads take one by one.
pub struct Work {
    /// The program (`Program`).
    pub program: Vec<u8>,
    /// What the stage takes of the engine's options.
    pub choices: u8,
    /// Where the instance's part of the heap ends.
    pub end: i64,
    /// The first function of each part, and how many it has.
    pub parts: Vec<(u32, u32)>,
    /// How many are taken, with the code that is of no part, the first.
    pub taken: AtomicUsize,
    pub made: Mutex<Made>,
}

/// What came of it.
#[derive(Default)]
pub struct Made {
    /// The instance's part of the heap (`Layout::places`).
    pub places: Box<[i32]>,
    /// The code of the glue, then of each part.
    pub parts: Vec<Option<Vec<Unit>>>,
    pub error: Option<Error>,
}

/// An instance's thread.
struct Talk {
    /// What the instance is asked next.
    job: Vec<u8>,
    to: To,
}

/// What an instance makes.
enum To {
    /// The program of a Wasm file, once it is there.
    Program(Vec<u8>),
    Parts(Parts),
}

/// One that takes parts of a module until none is left.
struct Parts {
    work: Arc<Work>,
    /// Which part it makes now, 0 the glue, or none before the first.
    now: Option<usize>,
    asks: Asks,
}

impl Part {
    /// Checks its functions, but for those in hd's low-level IR where `linked`
    /// says that hd's own link wrote the module: elsewhere such a body is Wasm
    /// that does not validate.
    pub fn validate(self, wasm: &[u8], linked: bool) -> Result<()> {
        let mut allocations = FuncValidatorAllocations::default();
        for (check, body) in self.checks {
            if linked && wasm[body.clone()].starts_with(&LOW) {
                continue;
            }
            let mut validator = check.into_validator(allocations);
            let start = body.start as u64;
            let body = FunctionBody::new(BinaryReader::new(&wasm[body], start));
            validator.validate(&body).map_err(bad)?;
            allocations = validator.into_allocations();
        }
        Ok(())
    }
}

impl Work {
    /// The job that starts an instance.
    fn module(&self) -> Vec<u8> {
        let mut job = vec![b'm', self.choices];
        job.extend(self.end.to_le_bytes());
        job.extend(&self.program);
        job
    }

    /// The job of a part, 0 the glue.
    fn job(&self, part: usize) -> Vec<u8> {
        let Some(part) = part.checked_sub(1) else {
            return vec![b'g'];
        };
        let (first, count) = self.parts[part];
        let mut job = vec![b'f'];
        job.extend(first.to_le_bytes());
        job.extend(count.to_le_bytes());
        job
    }

    /// Translates and compiles parts until none is left. Any number of threads
    /// may.
    pub fn run(self: &Arc<Work>, asks: Asks) {
        // Another thread may have taken the last one.
        if self.taken.load(Ordering::Relaxed) <= self.parts.len()
            && let Err(error) = self.serve(asks)
        {
            self.taken.store(usize::MAX / 2, Ordering::Relaxed);
            let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
            made.error.get_or_insert(error);
        }
    }

    fn serve(self: &Arc<Work>, asks: Asks) -> Result<()> {
        let parts = Parts {
            work: Arc::clone(self),
            now: None,
            asks,
        };
        talk(self.module(), To::Parts(parts))?;
        Ok(())
    }
}

/// Has a new instance answer `job` and those after it, and gives what it made.
fn talk(job: Vec<u8>, to: To) -> Result<To> {
    let stage = stage()?;
    let mut store = Store::new(stage.module().engine(), Talk { job, to });
    let instance = stage.instantiate(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&mut store, "hd.init")?
        .call(&mut store, ())?;
    instance
        .get_typed_func::<i32, i32>(&mut store, "hd.poll")?
        .call(&mut store, 0)?;
    Ok(store.into_data().to)
}

/// The program of a Wasm file, of which all but the functions' code is checked.
///
/// cost: a copy of the file and of the program, and one pass over its sections.
pub fn program_of(wasm: &[u8]) -> Result<Vec<u8>> {
    let mut job = vec![b'w'];
    job.extend(wasm);
    match talk(job, To::Program(Vec::new()))? {
        To::Program(program) => Ok(program),
        To::Parts(_) => Err(bad("the stage made something else")),
    }
}

impl Talk {
    /// The next job, or an empty one at the end.
    fn next(&mut self) -> Vec<u8> {
        if !self.job.is_empty() {
            return std::mem::take(&mut self.job);
        }
        let To::Parts(parts) = &mut self.to else {
            return Vec::new();
        };
        let part = parts.work.taken.fetch_add(1, Ordering::Relaxed);
        parts.now = Some(part);
        if part > parts.work.parts.len() {
            return Vec::new();
        }
        parts.work.job(part)
    }

    /// Takes the answer to the last job, or in column 2 why there is none.
    fn answer(&mut self, column: u8, bytes: &[u8]) -> Result<()> {
        if column != 1 {
            return Err(Error::msg(String::from_utf8_lossy(bytes)));
        }
        let parts = match &mut self.to {
            To::Parts(parts) => parts,
            To::Program(program) => {
                *program = bytes.to_vec();
                return Ok(());
            }
        };
        let Some(at) = parts.now else {
            let places = words(bytes).into_iter().map(u32::cast_signed).collect();
            parts
                .work
                .made
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .places = places;
            return Ok(());
        };
        let units = parts.asks.units(&words(bytes))?;
        let made = &mut *parts
            .work
            .made
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        made.parts[at] = Some(units);
        Ok(())
    }
}

/// The 32-bit words of an answer.
pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect()
}

/// The stage, compiled and with its imports. cost: about a tenth of a second,
/// once a process.
fn stage() -> Result<&'static InstancePre<Talk>> {
    static STAGE: OnceLock<std::result::Result<InstancePre<Talk>, String>> = OnceLock::new();
    let made = STAGE.get_or_init(|| load().map_err(|error| format!("QBE's stage: {error}")));
    made.as_ref().map_err(Error::msg)
}

fn load() -> Result<InstancePre<Talk>> {
    let mut parts = Vec::new();
    let mut rest: &[u8] = include_bytes!(env!("HD_QBE_FILES"));
    while let Some((length, after)) = rest.split_first_chunk() {
        let (part, after) = after.split_at(u32::from_le_bytes(*length) as usize);
        parts.push(part);
        rest = after;
    }
    let [program, places, functions @ ..] = &parts[..] else {
        return Err(Error::msg("its files are cut"));
    };
    let places = words(places);
    let mut config = Config::new();
    config.max_wasm_stack(4 << 20);
    let engine = Engine::new(&config)?;
    let module = Module::of_words(
        &engine,
        program,
        places.into_iter().map(u32::cast_signed).collect(),
        functions,
    )?;
    let mut linker = Linker::new(&engine);
    for import in module.imports() {
        let crate::ExternType::Func(ty) = import.ty() else {
            return Err(Error::msg("it imports more than functions"));
        };
        let name = import.name().to_owned();
        let call = move |caller: Caller<'_, Talk>, args: &[Val], results: &mut [Val]| {
            host(&name, caller, args, results)
        };
        linker.func_new(import.module(), import.name(), ty, call)?;
    }
    linker.instantiate_pre(&module)
}

/// The functions of the host that a stage calls: the compiler's three
/// (`selfhost/src/host.hd`), and those of every hd program. A list is lent as
/// its address and length, and other values cross in the exchange buffer, seven
/// bits a byte.
fn host(name: &str, mut caller: Caller<'_, Talk>, args: &[Val], results: &mut [Val]) -> Result<()> {
    let number = |k: usize| {
        args.get(k)
            .and_then(Val::i32)
            .map_or(0, |k| k.cast_unsigned() as usize)
    };
    let given = number(0)..number(0) + number(1);
    let memory = |caller: &mut Caller<'_, Talk>, name| {
        caller
            .get_export(name)
            .and_then(Extern::into_memory)
            .ok_or_else(|| Error::msg("a memory is missing"))
    };
    match name {
        "ask" => {
            let job = caller.data_mut().next();
            let (mut left, mut length) = (job.len(), Vec::new());
            while left > 0x7F {
                length.push(left.to_le_bytes()[0] | 0x80);
                left >>= 7;
            }
            length.push(left.to_le_bytes()[0]);
            caller.data_mut().job = job;
            memory(&mut caller, "hd.x")?.write(&mut caller, 0, &length)?;
            results[0] = Val::I32(i32::try_from(length.len())?);
        }
        "answer" => {
            let job = std::mem::take(&mut caller.data_mut().job);
            memory(&mut caller, "hd.heap")?.write(&mut caller, given.start, &job)?;
        }
        "bytes" => {
            let column = memory(&mut caller, "hd.x")?.data(&caller)[0];
            let bytes = memory(&mut caller, "hd.heap")?.data(&caller)[given].to_vec();
            caller.data_mut().answer(column, &bytes)?;
        }
        "hash_seed" => results[0] = Val::I64(0),
        "panic" => {}
        "stderr" => {
            let text = memory(&mut caller, "hd.x")?.data(&caller)[..number(0)].to_vec();
            return Err(Error::msg(String::from_utf8_lossy(&text)));
        }
        _ => return Err(Error::msg(format!("it calls `{name}`"))),
    }
    Ok(())
}
