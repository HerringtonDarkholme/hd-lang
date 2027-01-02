//! Every module but one is compiled by a program in hd, `selfhost/src/bin/image_stage.hd`,
//! which this engine runs. That program's own machine code is made here ([`super::of_words`]),
//! of what the program said of itself when it was built (`image_files.hd`).

use std::path::PathBuf;
use std::sync::OnceLock;

use super::Options;
use crate::{Caller, Config, Engine, Error, InstancePre, Linker, MappedRodata, Module, Result};
use crate::{Store, Val};

/// An instance's thread.
#[derive(Default)]
struct Talk {
    /// What the program is asked, then the answer to what it asked.
    answer: Vec<u8>,
    /// The bytes that the program reads last.
    reply: Vec<u8>,
    /// What it made, or why it made nothing.
    made: Option<std::result::Result<Vec<u8>, String>>,
    /// What it printed, which is why it stopped.
    printed: String,
    /// The constants, which its threads read at the same place.
    rodata: Option<std::sync::Arc<MappedRodata>>,
}

/// The image for `engine` of the module `wasm`, which hd's own link wrote for it or
/// [`super::check`] took.
///
/// cost: an instance, a copy of the module and one of the image beside the compile.
pub fn image_of(engine: &Engine, wasm: &[u8], is_linked: bool) -> Result<Vec<u8>> {
    let Options {
        epochs,
        counts,
        records,
        threads,
        ..
    } = engine.0.config.options;
    let choices = [
        is_linked,
        epochs,
        counts,
        records,
        cfg!(target_arch = "aarch64"),
    ];
    let choices = (choices.iter().rev()).fold(0, |all, choice| all << 1 | u8::from(*choice));
    let mut job = vec![choices];
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    job.extend(u32::try_from(threads.min(cores))?.to_le_bytes());
    job.extend(engine.compatibility().to_le_bytes());
    job.extend(wasm);
    let program = program()?;
    let talk = Talk {
        answer: job,
        ..Talk::default()
    };
    let mut store = Store::new(program.module().engine(), talk);
    let instance = program.instantiate(&mut store)?;
    store.data_mut().rodata = instance.shared_rodata(&store);
    let ended = instance
        .get_typed_func::<(), ()>(&mut store, "hd.init")?
        .call(&mut store, ())
        .and_then(|()| {
            instance
                .get_typed_func::<i32, i32>(&mut store, "hd.poll")?
                .call(&mut store, 0)
        });
    let Talk { made, printed, .. } = store.into_data();
    match (ended, made) {
        (Err(_), _) if !printed.is_empty() => Err(Error::msg(printed)),
        (Err(error), _) => Err(error),
        (Ok(_), Some(made)) => made.map_err(Error::msg),
        (Ok(_), None) => Err(Error::msg("the program that makes images made none")),
    }
}

/// Where a host keeps the code of the program from one process to the next, in a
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

/// Has this process take the program's code from a file, and leave it in one. The
/// first call counts, before the first module that is compiled.
pub fn keep_stage(files: StageFiles) {
    let _ = FILES.set(files);
}

/// The program, compiled and with its imports. cost: the map of a file, or less than
/// a second where there is none, once a process.
fn program() -> Result<&'static InstancePre<Talk>> {
    static PROGRAM: OnceLock<std::result::Result<InstancePre<Talk>, String>> = OnceLock::new();
    let made =
        PROGRAM.get_or_init(|| load().map_err(|error| format!("what makes images: {error}")));
    made.as_ref().map_err(Error::msg)
}

/// The program's module of its file, or else of its words, which then goes to
/// its file. A file that is cut is as good as none.
#[expect(unsafe_code, reason = "it runs the code of a file")]
fn module(engine: &Engine) -> Result<Module> {
    let Some(files) = FILES.get() else {
        return of_own_words(engine);
    };
    // The name has the hash of the program and of all that made its code.
    let name = format!("image-{:016x}.native", engine.compatibility());
    let kept = (files.find)(&name).and_then(|path| {
        // SAFETY: the host says that the file is one that `keep` wrote, and that
        // nothing changes it.
        unsafe { Module::deserialize_file(engine, path) }.ok()
    });
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let module = of_own_words(engine)?;
    (files.keep)(&name, &module.serialize()?);
    Ok(module)
}

/// What the program said of itself: its program without the code, its places, and
/// the words of its functions, in parts that threads share.
type OwnWords = (&'static [u8], Vec<u32>, Vec<Vec<u32>>);

/// cost: one pass over the program's files.
pub fn own_words() -> Result<OwnWords> {
    let cut = || Error::msg("its files are cut");
    let mut rest: &[u8] = include_bytes!(env!("HD_IMAGE_FILES"));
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

fn of_own_words(engine: &Engine) -> Result<Module> {
    let (program, places, functions) = own_words()?;
    let places = places.into_iter().map(u32::cast_signed).collect();
    Module::of_words(engine, program, places, &functions)
}

/// The stack of each of its threads, whose passes do not recurse.
const STACK: usize = 4 << 20;

fn load() -> Result<InstancePre<Talk>> {
    let mut config = Config::new();
    config.max_wasm_stack(STACK);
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

/// The functions of the host that the program calls: those of its trait
/// (`selfhost/src/host.hd`), and those of every hd program. Bytes are lent as
/// their address and length, and so are the arguments that are no bytes.
fn host(name: &str, mut caller: Caller<'_, Talk>, args: &[Val], results: &mut [Val]) -> Result<()> {
    let number = |k: usize| (args.get(k).and_then(Val::i64)).map_or(0, i64::cast_unsigned) as usize;
    match name {
        "ask" => {
            let request = lent(number(0), number(1));
            let talk = caller.data_mut();
            if let [os_memory @ (0 | 1), count @ ..] = request
                && let Some(count) = count.first_chunk()
            {
                let count = usize::try_from(u64::from_le_bytes(*count))?;
                let place = crate::layout::beside(*os_memory == 1, count)
                    .ok_or_else(|| Error::msg("no place is left beside another module"))?;
                talk.answer = place.to_le_bytes().to_vec();
            }
            let mut left = talk.answer.len();
            talk.reply.clear();
            while left > 0x7F {
                talk.reply.push(left.to_le_bytes()[0] | 0x80);
                left >>= 7;
            }
            talk.reply.push(left.to_le_bytes()[0]);
            let (at, length) = (talk.reply.as_mut_ptr(), talk.reply.len() as u64);
            caller.set_reply(at, length)?;
        }
        "answer" => {
            let answer = std::mem::take(&mut caller.data_mut().answer);
            if answer.len() != number(1) {
                return Err(Error::msg("a list is not as long as its answer"));
            }
            // SAFETY: the program lends a list of this length for the call alone.
            #[expect(unsafe_code, reason = "it writes what the program lends")]
            unsafe {
                std::ptr::copy_nonoverlapping(answer.as_ptr(), number(0) as *mut u8, answer.len());
            }
        }
        "bytes" => {
            let bytes = lent(number(0), number(1)).to_vec();
            caller.data_mut().made = Some(match lent(number(2), number(3)) {
                [1] => Ok(bytes),
                _ => Err(String::from_utf8_lossy(&bytes).into_owned()),
            });
        }
        "thread_spawn" => results[0] = Val::I32(spawned(caller.data(), number(0)).into()),
        "panic" => {}
        "stderr" => {
            let text = String::from_utf8_lossy(lent(number(0), number(1)));
            caller.data_mut().printed.push_str(&text);
        }
        _ => return Err(Error::msg(format!("it calls `{name}`"))),
    }
    Ok(())
}

/// The bytes that the program lends a call.
#[expect(unsafe_code, reason = "it reads what the program lends")]
fn lent<'a>(at: usize, length: usize) -> &'a [u8] {
    if length == 0 {
        return &[];
    }
    // SAFETY: the program lends them for the call alone, and no caller keeps them.
    unsafe { std::slice::from_raw_parts(at as *const u8, length) }
}

/// Starts a thread of the program, whose state is at `block`, and says whether it did.
/// It prints why it stopped, and its program sees that it did.
///
/// cost: a thread and an instance.
fn spawned(talk: &Talk, block: usize) -> bool {
    let rodata = talk.rodata.clone();
    let run = move || -> Result<()> {
        let program = program()?;
        let talk = Talk {
            rodata: rodata.clone(),
            ..Talk::default()
        };
        let mut store = Store::new(program.module().engine(), talk);
        if let Some(rodata) = rodata {
            store.set_shared_rodata(rodata);
        }
        let instance = program.instantiate(&mut store)?;
        let start = (instance.get_func(&mut store, "hd.thread"))
            .ok_or_else(|| Error::msg("the program starts no threads"))?;
        let given = Val::I64((block as u64).cast_signed());
        let ended = start.call(&mut store, &[given, Val::I32(0)], &mut []);
        if let Err(error) = ended {
            eprintln!(
                "hd: a thread that compiles stopped: {error}\n{}",
                store.data().printed
            );
            start.call(&mut store, &[given, Val::I32(2)], &mut [])?;
            // The state word is the fifth of the block (`thread_start` in
            // `selfhost/src/emit/rt/entry.hd`).
            crate::os_notify((block + 4 * size_of::<u64>()) as *const _)?;
        }
        Ok(())
    };
    let thread = std::thread::Builder::new().name("hd-compile".into());
    // cost: a thread for each that the program which makes images asks for, by `HD_JOBS`.
    thread.stack_size(STACK + (8 << 20)).spawn(run).is_ok()
}
