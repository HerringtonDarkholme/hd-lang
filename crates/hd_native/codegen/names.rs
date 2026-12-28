//! The symbol of each function of a stage: what its source calls it and the
//! shape of its control flow, in place of its number.
//!
//! `rustc` looks a function up in a profile of the branches by its symbol, and
//! takes what it finds only where the control flow is the same. An edit
//! changes the number of every function behind it, so by their numbers a
//! profile held for no other commit. By these names, `rustc` took 88% of the
//! counts of a profile for the stages of ten hours and 23 landings later
//! (2026-12-28, #3384). A hash of all that a function does would lose a fifth
//! to a third of the code in that time, since an edit moves the addresses and
//! the fields that others read.
//!
//! Prior art: LLVM's `PGOInstrumentation` tells functions apart by their
//! symbol and the hash of their control flow, too.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use wasmparser::{FuncType, FunctionBody, Operator};

use super::translate::{Result, bad};

/// FNV-1a. Its result is the same with every `rustc`, as a published profile
/// needs, which `std`'s hasher does not promise.
struct Hash(u64);

impl Hash {
    fn new() -> Hash {
        Hash(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        }
    }

    fn branch(&mut self, kind: u8, depth: u32) {
        self.bytes(&[kind]);
        self.bytes(&depth.to_le_bytes());
    }
}

/// Adds the control flow of `body` to `hash`.
fn control(body: &FunctionBody<'_>, hash: &mut Hash) -> Result<()> {
    let mut operators = body.get_operators_reader().map_err(bad)?;
    while !operators.eof() {
        match operators.read().map_err(bad)? {
            Operator::Block { .. } => hash.bytes(b"b"),
            Operator::Loop { .. } => hash.bytes(b"l"),
            Operator::If { .. } => hash.bytes(b"i"),
            Operator::Else => hash.bytes(b"e"),
            Operator::End => hash.bytes(b"."),
            Operator::Br { relative_depth } => hash.branch(b'g', relative_depth),
            Operator::BrIf { relative_depth } => hash.branch(b'?', relative_depth),
            Operator::BrTable { targets } => {
                hash.branch(b't', targets.len());
                for depth in targets.targets() {
                    hash.branch(b'g', depth.map_err(bad)?);
                }
                hash.branch(b'g', targets.default());
            }
            Operator::Return
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. } => hash.bytes(b"r"),
            Operator::Unreachable => hash.bytes(b"u"),
            Operator::Select | Operator::TypedSelect { .. } => hash.bytes(b"s"),
            Operator::CallIndirect { .. } => hash.bytes(b"c"),
            _ => {}
        }
    }
    Ok(())
}

/// The symbols of the functions of `stage` that have a body, in their order:
/// `sources` has the names that some have in their source, by their place, and
/// a signature goes with each body.
///
/// Those that are alike, such as the instances of one generic function, are
/// told apart by their order.
///
/// cost: one pass over the bodies.
pub fn symbols<'a>(
    stage: &str,
    sources: &BTreeMap<usize, &str>,
    functions: impl Iterator<Item = (&'a FuncType, &'a FunctionBody<'a>)>,
) -> Result<Vec<String>> {
    let mut alike: BTreeMap<String, u32> = BTreeMap::new();
    let mut symbols = Vec::new();
    for (at, (ty, body)) in functions.enumerate() {
        let source = sources.get(&at).copied().unwrap_or_default();
        let mut hash = Hash::new();
        hash.bytes(source.as_bytes());
        for (kind, types) in [(b'(', ty.params()), (b')', ty.results())] {
            hash.bytes(&[kind]);
            for ty in types {
                hash.bytes(ty.to_string().as_bytes());
                hash.bytes(b",");
            }
        }
        control(body, &mut hash)?;
        // No library has a name like it. What is in front of the hash is for
        // the reader of a profiler's report.
        let mut symbol = format!("hd_{stage}_");
        for c in source.chars() {
            symbol.push(if c.is_ascii_alphanumeric() { c } else { '_' });
        }
        let _ = write!(symbol, "_{:016x}", hash.0);
        let before = alike.entry(symbol.clone()).or_default();
        *before += 1;
        if *before > 1 {
            // Never another's: a name ends in sixteen digits or in `_N` after
            // them.
            let _ = write!(symbol, "_{before}");
        }
        symbols.push(symbol);
    }
    Ok(symbols)
}

/// The names in `section`, a module's `hd.positions`
/// (`selfhost/src/diag/frames.hd`), by the function's index: of each one that
/// an instruction of can end the program.
pub fn sources(section: &[u8]) -> Result<BTreeMap<u32, &str>> {
    let mut at = Leb(section);
    let mut texts = Vec::new();
    for _ in 0..at.number()? {
        let length = at.number()?;
        let (text, rest) = (at.0.split_at_checked(length as usize)).ok_or(BROKEN)?;
        texts.push(std::str::from_utf8(text).map_err(bad)?);
        at.0 = rest;
    }
    let mut names = BTreeMap::new();
    for _ in 0..at.number()? {
        let (function, _file, name) = (at.number()?, at.number()?, at.number()?);
        names.insert(function, *texts.get(name as usize).ok_or(BROKEN)?);
        for _ in 0..at.number()? {
            at.number()?;
        }
    }
    Ok(names)
}

const BROKEN: &str = "its section `hd.positions` does not read";

/// Numbers in LEB128.
struct Leb<'a>(&'a [u8]);

impl Leb<'_> {
    fn number(&mut self) -> Result<u32> {
        let mut number = 0u64;
        for shift in (0..35).step_by(7) {
            let (byte, rest) = self.0.split_first().ok_or(BROKEN)?;
            self.0 = rest;
            number |= u64::from(byte & 127) << shift;
            if *byte < 128 {
                return u32::try_from(number).map_err(bad);
            }
        }
        Err(BROKEN.to_owned())
    }
}
