//! A module to machine code: threads take its functions part by part, each
//! to QBE's input and through QBE, then all of them are linked into one image.

pub mod meta;
pub mod qbe;
mod translate;

use std::ops::Range;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, PoisonError};

use wasmparser::{BinaryReader, Parser, Payload, ValidPayload, Validator, WasmFeatures};

use crate::Result;
use crate::layout::{self, EVERY_REQUEST, Layout};
use meta::{Meta, bad};
use qbe::{Loc, Object};
use translate::{Made, Part, Work};

/// The choices that a module's code depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Whether code looks if it should stop.
    pub epochs: bool,
    /// Whether more than one thread compiles.
    pub parallel: bool,
}

/// The code of a module, which runs at any address.
#[derive(Default)]
pub struct Code {
    /// The functions' code, then the constants.
    pub image: Vec<u8>,
    /// Where the constants start.
    pub text: u32,
    /// Where each function is, the imports first, then where the last ends.
    pub funcs: Vec<u32>,
    /// Where the code is that calls a function of each type.
    pub entries: Vec<u32>,
    pub locs: Vec<Loc>,
}

/// How many bytes of functions go to QBE in one call: enough that starting
/// one costs nothing beside it, and few enough that threads share a module.
const PART: usize = 24 << 10;

/// The features of the Wasm that hd and its users' modules may use.
fn features() -> WasmFeatures {
    WasmFeatures::WASM2
        | WasmFeatures::EXTENDED_CONST
        | WasmFeatures::MEMORY64
        | WasmFeatures::MULTI_MEMORY
        | WasmFeatures::TAIL_CALL
        | WasmFeatures::THREADS
        | WasmFeatures::WIDE_ARITHMETIC
}

/// Checks all of `wasm` but its functions' code, which it cuts into parts.
fn parts(wasm: &[u8], imported: u32) -> Result<Vec<Mutex<Part>>> {
    let mut validator = Validator::new_with_features(features());
    let mut parts: Vec<Part> = Vec::new();
    let mut end = 0;
    for (payload, first) in Parser::new(0).parse_all(wasm).map(|payload| (payload, imported)) {
        let payload = payload.map_err(bad)?;
        if let Payload::CodeSectionStart { range, .. } = &payload {
            let mut section = BinaryReader::new(&wasm[place_of(range)], range.start);
            section.read_var_u32().map_err(bad)?;
            end = section.original_position() as usize;
        }
        if let ValidPayload::Func(check, body) = validator.payload(&payload).map_err(bad)? {
            let body = place_of(&body.range());
            let from = std::mem::replace(&mut end, body.end);
            match parts.last_mut().filter(|part| part.bytes.len() < PART) {
                Some(part) => {
                    part.bytes.end = body.end;
                    part.checks.push((check, body));
                }
                None => {
                    let first = parts.last().map_or(first, |last| last.first + last.checks.len() as u32);
                    parts.push(Part { first, bytes: from..body.end, checks: vec![(check, body)] });
                }
            }
        }
    }
    Ok(parts.into_iter().map(Mutex::new).collect())
}

fn place_of(range: &Range<u64>) -> Range<usize> {
    range.start as usize..range.end as usize
}

/// Compiles `wasm`, which `rest` is without its functions' code and `meta`
/// describes.
pub fn compile(wasm: &[u8], rest: &[u8], meta: &Meta, options: Options) -> Result<(Layout, Code)> {
    let end = layout::end(meta).ok_or_else(|| bad("the module has too many globals and tables"))?;
    let parts = parts(wasm, meta.imported_funcs)?;
    let texts = parts.len() + 1;
    let made = Made { objects: std::iter::repeat_with(|| None).take(texts).collect(), ..Made::default() };
    let work = Arc::new(Work {
        wasm: wasm.to_vec(),
        rest: rest.to_vec(),
        epochs: options.epochs,
        end,
        parts,
        taken: AtomicUsize::new(0),
        made: Mutex::new(made),
    });
    let threads = if options.parallel { rayon::current_num_threads().min(texts) } else { 1 };
    rayon::scope(|scope| {
        for _ in 1..threads {
            scope.spawn(|_| work.run());
        }
        work.run();
    });
    let made = std::mem::take(&mut *work.made.lock().unwrap_or_else(PoisonError::into_inner));
    if let Some(error) = made.error {
        return Err(error);
    }
    let layout = Layout::new(meta, made.places, end);
    let objects = made.objects.into_iter().collect::<Option<Vec<_>>>();
    let (Some(layout), Some(objects)) = (layout, objects) else {
        return Err(bad("the translation left a part out"));
    };
    Ok((layout, link(meta, &objects)?))
}

/// Compiles the texts of a module's glue and functions, which came with it.
pub fn of_texts(meta: &Meta, texts: &[&[u8]]) -> Result<Code> {
    // Threads of their own: one of the pool may wait for the outcome.
    let objects = std::thread::scope(|scope| {
        let threads = texts.iter().map(|text| scope.spawn(|| qbe::compile(text.to_vec())));
        let threads: Vec<_> = threads.collect();
        let join = |thread: std::thread::ScopedJoinHandle<'_, _>| thread.join().map_err(|_| bad("QBE stopped"))?;
        threads.into_iter().map(join).collect::<Result<Vec<Object>>>()
    });
    link(meta, &objects?)
}

/// Puts the parts after one another, all code before all constants.
fn link(meta: &Meta, objects: &[Object]) -> Result<Code> {
    let mut code = Code {
        funcs: vec![0; meta.funcs.len()],
        entries: vec![0; meta.types.len()],
        ..Code::default()
    };
    let mut requests = [0; EVERY_REQUEST.len()];
    let mut texts = Vec::new();
    for object in objects {
        let at = align(&mut code.image, 0xCC)?;
        texts.push(at);
        code.image.extend(&object.text);
        code.locs.extend(object.locs.iter().map(|loc| Loc { offset: loc.offset + at, ..*loc }));
        for symbol in &object.symbols {
            if let Some(name) = &symbol.name
                && symbol.section != qbe::UNDEFINED
            {
                *place(&mut code, &mut requests, name)? = at + symbol.offset;
            }
        }
    }
    code.text = align(&mut code.image, 0xCC)?;
    for (object, text) in objects.iter().zip(texts) {
        let rodata = align(&mut code.image, 0)?;
        code.image.extend(&object.rodata);
        for relocation in &object.relocations {
            let symbol = &object.symbols[relocation.symbol as usize];
            let to = match &symbol.name {
                Some(name) => *place(&mut code, &mut requests, name)?,
                None if symbol.section == qbe::RODATA => rodata + symbol.offset,
                None => text + symbol.offset,
            };
            let at = text + relocation.offset;
            let value = i64::from(to) + i64::from(relocation.add) - i64::from(at);
            let value = i32::try_from(value).map_err(bad)?;
            code.image[at as usize..][..4].copy_from_slice(&value.to_le_bytes());
        }
    }
    for ty in 0..code.entries.len() {
        let first = meta.canonical(u32::try_from(ty).map_err(bad)?);
        code.entries[ty] = code.entries[first as usize];
    }
    Ok(code)
}

/// Pads `image` for a part, and says where that starts.
fn align(image: &mut Vec<u8>, with: u8) -> Result<u32> {
    image.resize(image.len().next_multiple_of(16), with);
    u32::try_from(image.len()).map_err(bad)
}

/// Where the function of `name` (`selfhost/src/qbe/il.hd`) is.
fn place<'a>(code: &'a mut Code, requests: &'a mut [u32], name: &str) -> Result<&'a mut u32> {
    let index = name.get(1..).and_then(|index| index.parse::<usize>().ok());
    let list = match name.as_bytes().first() {
        Some(b'f') => &mut code.funcs[..],
        Some(b'e') => &mut code.entries[..],
        _ => requests,
    };
    index.and_then(|index| list.get_mut(index)).ok_or_else(|| bad(format!("code calls `{name}`")))
}

