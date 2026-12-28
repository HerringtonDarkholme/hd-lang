//! A module to machine code: each part of its functions to QBE's input and
//! through QBE on any thread, then all of them linked into one image.

pub mod arith;
pub mod atomic;
pub mod func;
pub mod il;
pub mod meta;
pub mod qbe;
pub mod vector;

use std::ffi::CString;

use rayon::prelude::*;
use wasmparser::{
    FuncToValidate, FunctionBody, Parser, Validator, ValidPayload,
    ValidatorResources, WasmFeatures,
};

use crate::Result;
use crate::layout::{EVERY_REQUEST, Layout};
use func::Env;
use il::Il;
use meta::{Meta, bad};
use qbe::{Loc, Object};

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

type Body<'a> = (FuncToValidate<ValidatorResources>, FunctionBody<'a>);

/// Checks all of `wasm` but its functions' code, which it returns.
fn validate(wasm: &[u8]) -> Result<Vec<Body<'_>>> {
    let mut validator = Validator::new_with_features(features());
    let mut bodies = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        if let ValidPayload::Func(func, body) = validator.payload(&payload.map_err(bad)?).map_err(bad)? {
            bodies.push((func, body));
        }
    }
    Ok(bodies)
}

/// Reads and checks a module's parts besides its code.
pub fn read(wasm: &[u8]) -> Result<(Meta, Layout)> {
    let meta = Meta::read(wasm)?;
    let layout = Layout::of(&meta).ok_or_else(|| bad("the module has too many globals and tables"))?;
    Ok((meta, layout))
}

/// Compiles `wasm`, whose parts `meta` and `layout` are.
pub fn compile(wasm: &[u8], meta: &Meta, layout: &Layout, options: Options) -> Result<Code> {
    let bodies = validate(wasm)?;
    let env = Env { meta, layout, epochs: options.epochs };
    let mut parts = Vec::new();
    let mut rest = bodies.into_iter().zip(meta.imported_funcs..).peekable();
    while rest.peek().is_some() {
        let mut size = 0;
        parts.push(std::iter::from_fn(|| {
            let next = rest.next_if(|_| size < PART)?;
            size += next.0.1.as_bytes().len();
            Some(next)
        }).collect::<Vec<(Body<'_>, u32)>>());
    }
    let one = |part: Vec<(Body<'_>, u32)>| {
        let mut il = Il::new();
        let mut allocations = wasmparser::FuncValidatorAllocations::default();
        for ((func, body), index) in part {
            let mut validator = func.into_validator(allocations);
            func::function(&mut il, &env, index, &body, &mut validator)?;
            allocations = validator.into_allocations();
        }
        object(il)
    };
    let glue = || {
        let mut il = Il::new();
        for import in 0..meta.imported_funcs {
            func::import(&mut il, &env, import);
        }
        for ty in (0..).take(meta.types.len()).filter(|ty| meta.canonical(*ty) == *ty) {
            func::entry(&mut il, &env, ty);
        }
        for request in EVERY_REQUEST {
            func::request(&mut il, &env, request);
        }
        object(il)
    };
    let objects: Vec<Result<Object>> = if options.parallel && !parts.is_empty() {
        let (first, others) = rayon::join(glue, || parts.into_par_iter().map(one).collect::<Vec<_>>());
        std::iter::once(first).chain(others).collect()
    } else {
        std::iter::once(glue()).chain(parts.into_iter().map(one)).collect()
    };
    link(meta, objects.into_iter().collect::<Result<_>>()?)
}

fn object(il: Il) -> Result<Object> {
    if let Some(at) = std::env::var_os("HD_ENGINE_IL") {
        // Which function to read when one is wrong.
        let name = format!("{:?}.ssa", std::thread::current().id());
        std::fs::write(std::path::Path::new(&at).join(name), &il.text).map_err(bad)?;
    }
    qbe::compile(&CString::new(il.text).map_err(bad)?)
}

/// Puts the parts after one another, all code before all constants.
fn link(meta: &Meta, objects: Vec<Object>) -> Result<Code> {
    let mut code = Code {
        funcs: vec![0; meta.funcs.len()],
        entries: vec![0; meta.types.len()],
        ..Code::default()
    };
    let mut requests = [0; EVERY_REQUEST.len()];
    let mut texts = Vec::new();
    for object in &objects {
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

/// Where the function of `name` (`Il::name`) is.
fn place<'a>(code: &'a mut Code, requests: &'a mut [u32], name: &str) -> Result<&'a mut u32> {
    let index = name.get(1..).and_then(|index| index.parse::<usize>().ok());
    let list = match name.as_bytes().first() {
        Some(b'f') => &mut code.funcs[..],
        Some(b'e') => &mut code.entries[..],
        _ => requests,
    };
    index.and_then(|index| list.get_mut(index)).ok_or_else(|| bad(format!("code calls `{name}`")))
}

