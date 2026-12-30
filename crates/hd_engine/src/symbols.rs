//! Tells a profiler of the system what the code of a module is
//! ([`Profiler`]): where each function of it is, and its name, if the module
//! names it.
//!
//! cost: nothing without a profiler; with one, a line or a record for each
//! function of a module, once.

use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use wasmparser::{KnownCustom, Name, Parser, Payload};

use crate::code::Inner;
use crate::engine::Profiler;
use crate::{Error, Result};

/// The code of a function, or of the part of it that seldom runs.
struct Symbol<'a> {
    address: usize,
    code: &'a [u8],
    name: String,
}

/// The names of a module's functions, where it has any.
fn names(wasm: &[u8]) -> hd_base::HashMap<u32, String> {
    let sections = Parser::new(0).parse_all(wasm).filter_map(Result::ok);
    let names = sections.filter_map(|section| match section {
        Payload::CustomSection(section) => match section.as_known() {
            KnownCustom::Name(names) => Some(names.into_iter().filter_map(Result::ok)),
            _ => None,
        },
        _ => None,
    });
    let functions = names.flatten().filter_map(|names| match names {
        Name::Function(functions) => Some(functions.into_iter().filter_map(Result::ok)),
        _ => None,
    });
    let functions = functions.flatten();
    functions.map(|f| (f.index, f.name.to_owned())).collect()
}

/// The functions of `module` that have code, by address.
fn symbols(module: &Inner) -> Vec<Symbol<'_>> {
    let names = names(module.rest());
    let name = |func: u32| {
        let name = names.get(&func).map(|name| format!("::{name}"));
        format!("wasm[0]::function[{func}]{}", name.unwrap_or_default())
    };
    let mut starts: Vec<(u32, String)> = Vec::new();
    let of = |at: &[u8; 4]| u32::from_le_bytes(*at);
    let entries = module.entries().iter();
    starts.extend(entries.map(|at| (of(at), "wasm entry".to_owned())));
    starts.extend(
        (0..)
            .zip(module.funcs())
            .map(|(func, at)| (of(at), name(func))),
    );
    let colds = module.colds().iter();
    starts.extend(colds.map(|[at, func]| (of(at), format!("{}.cold", name(of(func))))));
    hd_base::SliceSort::sort_stable_by_key(&mut starts[..], |(at, _)| *at);
    let code = module.machine_code();
    let ends = starts.iter().skip(1).map(|(at, _)| *at as usize);
    let ends: Vec<usize> = ends.chain([code.len()]).collect();
    let symbols = starts
        .into_iter()
        .zip(ends)
        .filter_map(|((at, name), end)| {
            // A function whose body is in place of the one call of it has no code.
            let code = code.get(at as usize..end).filter(|code| !code.is_empty())?;
            let address = code.as_ptr() as usize;
            Some(Symbol {
                address,
                code,
                name,
            })
        });
    symbols.collect()
}

/// Has the profiler know the code of `module`, which runs from now on.
pub fn register(profiler: Profiler, module: &Inner) -> Result<()> {
    match profiler {
        Profiler::PerfMap => perf_map(&symbols(module)),
        Profiler::JitDump => jit_dump(&symbols(module)),
    }
}

/// A file of this process that every module's symbols are added to.
type Shared = OnceLock<std::io::Result<Mutex<File>>>;

/// Adds `bytes` to the file, which `open` makes for the first module.
fn add(
    shared: &'static Shared,
    open: impl FnOnce() -> std::io::Result<File>,
    bytes: &[u8],
) -> Result<()> {
    let file = shared.get_or_init(|| open().map(Mutex::new));
    let file = (file.as_ref()).map_err(|e| Error::msg(format!("the profiler's file: {e}")))?;
    let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(file.write_all(bytes)?)
}

/// `tools/perf/Documentation/jit-interface.txt` of Linux: a line has the
/// address, the size and the name.
fn perf_map(symbols: &[Symbol<'_>]) -> Result<()> {
    static FILE: Shared = OnceLock::new();
    if cfg!(windows) {
        return Err(Error::msg("no profiler reads a perf map on Windows"));
    }
    let mut lines = Vec::new();
    for s in symbols {
        writeln!(lines, "{:x} {:x} {}", s.address, s.code.len(), s.name)?;
    }
    // The profiler looks for it there, whatever `TMPDIR` says.
    let path = PathBuf::from(format!("/tmp/perf-{}.map", std::process::id()));
    add(&FILE, || File::create(path), &lines)
}

#[cfg(not(target_os = "linux"))]
fn jit_dump(_: &[Symbol<'_>]) -> Result<()> {
    Err(Error::msg("only `perf` on Linux reads a jitdump"))
}

/// `tools/perf/Documentation/jitdump-specification.txt` of Linux: a header,
/// then a record for each function.
#[cfg(target_os = "linux")]
fn jit_dump(symbols: &[Symbol<'_>]) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static FILE: Shared = OnceLock::new();
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    /// Of a record: its kind, its length and its time.
    const RECORD: usize = 4 + 4 + 8;
    let time = || {
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let nanos = now.tv_sec * 1_000_000_000 + now.tv_nsec;
        nanos.cast_unsigned()
    };
    let process = std::process::id();
    let thread = rustix::thread::gettid().as_raw_nonzero().get();
    let mut records = Vec::new();
    for symbol in symbols {
        let length = RECORD + 4 + 4 + 4 * 8 + symbol.name.len() + 1 + symbol.code.len();
        let address = symbol.address as u64;
        // A `JIT_CODE_LOAD`.
        records.extend(0u32.to_le_bytes());
        records.extend((length as u32).to_le_bytes());
        records.extend(time().to_le_bytes());
        records.extend(process.to_le_bytes());
        records.extend(thread.to_le_bytes());
        records.extend(address.to_le_bytes());
        records.extend(address.to_le_bytes());
        records.extend((symbol.code.len() as u64).to_le_bytes());
        records.extend(NUMBER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        records.extend(symbol.name.as_bytes());
        records.push(0);
        records.extend(symbol.code);
    }
    let open = || {
        let path = format!("jit-{process}.dump");
        let mut options = File::options();
        let mut file = options
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        // As in the header of an ELF file.
        let machine: u32 = if cfg!(target_arch = "aarch64") {
            183
        } else {
            62
        };
        let mut header = Vec::new();
        for word in [u32::from_be_bytes(*b"JiTD"), 1, 40, machine, 0, process] {
            header.extend(word.to_le_bytes());
        }
        header.extend(time().to_le_bytes());
        header.extend(0u64.to_le_bytes());
        file.write_all(&header)?;
        mark(&file)?;
        Ok(file)
    };
    add(&FILE, open, &records)
}

/// Maps a page of the file as code, for as long as the process runs: `perf`
/// finds the file by that mapping in what it recorded.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn mark(file: &File) -> std::io::Result<()> {
    use rustix::mm::{MapFlags, ProtFlags, mmap};
    let access = ProtFlags::READ | ProtFlags::EXEC;
    let length = crate::os::page_size();
    // SAFETY: the kernel chooses where, and nothing reads the page.
    unsafe {
        mmap(
            std::ptr::null_mut(),
            length,
            access,
            MapFlags::PRIVATE,
            file,
            0,
        )
    }?;
    Ok(())
}
