//! The compiler's stage that makes QBE's input of a program, itself a program in
//! hd (`selfhost/src/qbe`), and what runs it: this engine. Its own code is made
//! of what it said of itself (`selfhost/src/bin/qbe_files.hd`).

use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use wasmparser::{
    BinaryReader, FuncToValidate, FuncValidatorAllocations, FunctionBody, ValidatorResources,
};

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

/// The bit of [`Work::choices`] for code that counts its instructions.
pub const COUNTS: u8 = 2;

/// The parts of a program's functions, which threads take one by one.
pub struct Work {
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
    /// Checks its functions.
    pub fn validate(self, wasm: &[u8]) -> Result<()> {
        let mut allocations = FuncValidatorAllocations::default();
        for (check, body) in self.checks {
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
    /// Whether what its compile does goes in the report (`HD_WORK`): not for a
    /// module whose code counts, as that is a stage of the compiler itself.
    fn is_reported(&self) -> bool {
        self.choices & COUNTS == 0 && hd_base::work::on()
    }

    /// The job that starts an instance.
    fn module(&self, program: &[u8]) -> Vec<u8> {
        let mut job = vec![b'm', self.choices];
        job.extend(self.end.to_le_bytes());
        job.extend(program);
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

    /// Translates and compiles parts of `program` (`Program`) until none is left. Any
    /// number of threads may.
    pub fn run(self: &Arc<Work>, program: &[u8], asks: Asks) {
        // Another thread may have taken the last one.
        if self.taken.load(Ordering::Relaxed) <= self.parts.len()
            && let Err(error) = self.serve(program, asks)
        {
            self.taken.store(usize::MAX / 2, Ordering::Relaxed);
            let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
            made.error.get_or_insert(error);
        }
    }

    fn serve(self: &Arc<Work>, program: &[u8], asks: Asks) -> Result<()> {
        let parts = Parts {
            work: Arc::clone(self),
            now: None,
            asks,
        };
        talk(self.module(program), To::Parts(parts))?;
        Ok(())
    }
}

/// Has a new instance answer `job` and those after it, and gives what it made.
fn talk(job: Vec<u8>, to: To) -> Result<To> {
    let stage = stage()?;
    let mut store = Store::new(stage.module().engine(), Talk { job, to });
    // The code counts whether it is reported or not.
    let counts = store.set_fuel(u64::MAX).is_ok()
        && !matches!(&store.data().to, To::Parts(parts) if !parts.work.is_reported());
    let instance = stage.instantiate(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&mut store, "hd.init")?
        .call(&mut store, ())?;
    instance
        .get_typed_func::<i32, i32>(&mut store, "hd.poll")?
        .call(&mut store, 0)?;
    if counts {
        let ran = u64::MAX - store.get_fuel()?;
        hd_base::work::add(hd_base::work::Counter::NativeFuel, ran);
    }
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
        let units = parts.asks.units(&words(bytes), parts.work.is_reported())?;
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

/// Where a host keeps the code of the stage from one process to the next, in a
/// file that nothing changes once it is there.
#[derive(Clone, Copy)]
pub struct StageFiles {
    /// The file `name`, if there is one that only this user or a release wrote:
    /// the code in it runs.
    pub find: fn(name: &str) -> Option<PathBuf>,
    /// Puts `image` in the file `name`, whole or not at all.
    pub keep: fn(name: &str, image: &[u8]),
}

static FILES: OnceLock<StageFiles> = OnceLock::new();

/// Has this process take the stage's code from a file, and leave it in one. The
/// first call counts, before the first module that is compiled.
pub fn keep_stage(files: StageFiles) {
    let _ = FILES.set(files);
}

/// The stage's code, for a release to hold, and the name of its file, which
/// says what made it. cost: a compile of the stage, or a copy of its code.
pub fn stage_image() -> Result<(String, Vec<u8>)> {
    let module = stage()?.module();
    Ok((file_name(module.engine()), module.serialize()?))
}

/// The name has the hash of the stage and of all that made its code.
fn file_name(engine: &Engine) -> String {
    format!("qbe-{:016x}.native", engine.compatibility())
}

/// The stage, compiled and with its imports. cost: the map of a file, or about a
/// tenth of a second where there is none, once a process.
fn stage() -> Result<&'static InstancePre<Talk>> {
    static STAGE: OnceLock<std::result::Result<InstancePre<Talk>, String>> = OnceLock::new();
    let made = STAGE.get_or_init(|| load().map_err(|error| format!("QBE's stage: {error}")));
    made.as_ref().map_err(Error::msg)
}

/// The stage's module of its file, or else of its code in QBE's input, which
/// then goes to its file. A file that is cut is as good as none.
#[expect(unsafe_code, reason = "it runs the code of a file")]
fn module(engine: &Engine) -> Result<Module> {
    let Some(files) = FILES.get() else {
        return compiled(engine);
    };
    let name = file_name(engine);
    let kept = (files.find)(&name).and_then(|path| {
        // SAFETY: the host says that the file is one that `keep` wrote or that a
        // release has (`stage_image`), and that nothing changes it.
        unsafe { Module::deserialize_file(engine, path) }.ok()
    });
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let module = compiled(engine)?;
    (files.keep)(&name, &module.serialize()?);
    Ok(module)
}

/// What the stage said of itself: its program without the code, its places, and
/// the words of its functions, in parts that threads share.
type OwnWords = (&'static [u8], Vec<u32>, Vec<Vec<u32>>);

/// The stage's files, or with `counts` those whose code counts what it runs.
fn own_files(counts: bool) -> &'static [u8] {
    #[cfg(counts_qbe)]
    if counts {
        return include_bytes!(env!("HD_QBE_COUNTED"));
    }
    let _ = counts;
    include_bytes!(env!("HD_QBE_FILES"))
}

/// Whether the stage counts what it runs: `hd` reports its work, and this build
/// has the words for it.
fn counts() -> bool {
    cfg!(counts_qbe) && hd_base::work::on()
}

/// cost: one pass over the stage's files.
pub fn own_words() -> Result<OwnWords> {
    let cut = || Error::msg("its files are cut");
    let mut rest: &[u8] = own_files(counts());
    let mut next = || {
        let (length, after) = rest.split_first_chunk()?;
        let part;
        (part, rest) = after.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        Some(part)
    };
    let program = next().ok_or_else(cut)?;
    let places = small_words(next().ok_or_else(cut)?);
    let functions = std::iter::from_fn(next).map(small_words).collect();
    Ok((program, places, functions))
}

/// The words in `bytes`, seven bits a byte, the low ones first.
fn small_words(bytes: &[u8]) -> Vec<u32> {
    let mut words = Vec::with_capacity(bytes.len() / 2);
    let (mut word, mut shift) = (0, 0);
    for byte in bytes {
        word |= u32::from(byte & 0x7F) << shift;
        shift += 7;
        if *byte < 0x80 {
            words.push(word);
            (word, shift) = (0, 0);
        }
    }
    words
}

fn compiled(engine: &Engine) -> Result<Module> {
    let (program, places, functions) = own_words()?;
    let places = places.into_iter().map(u32::cast_signed).collect();
    Module::of_words(engine, program, places, &functions)
}

fn load() -> Result<InstancePre<Talk>> {
    let mut config = Config::new();
    config.max_wasm_stack(4 << 20);
    config.consume_fuel(counts());
    let engine = Engine::new(&config)?;
    let module = module(&engine)?;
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
