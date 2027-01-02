//! What an edit leaves of a module: the functions whose words the stage would
//! write again as they were.
//!
//! Those of a function are made of its code, of the codes of the bodies in place
//! of its calls, of one word for each of those and of each function that it calls,
//! and of what the module has for all (the job `e` of `selfhost/src/qbe/jobs.hd`).
//! So a store has a hash of each code and that word, beside what it keeps of its last
//! module, and a function for which none of them changed is neither translated nor
//! hashed again. It gets its new place alone. rustc's query system
//! marks a result green by the same rule: its own inputs are as they were, and so
//! is each result that it read.
//!
//! cost: a hash of all code, and a step for each name of each function. So
//! an edit of one function has the stage read the module once and translate that
//! function and those that its body is in.

use sha2::{Digest as _, Sha256};

use super::DATA;
use super::program::{CODE, CODES, Program, REFERS, cut};
use super::units::{Key, Place, first, hash_of};
use crate::Result;

/// The bits of a function's word that say how its callers take it, which are zeros
/// for one that is moved into its only caller and so has no code of its own
/// (`SEEN` of `selfhost/src/qbe/uses.hd`).
const SEEN: u32 = 31;
/// The names of a function that is in Wasm.
const WASM: u32 = u32::MAX;

/// What the words of one function are made of.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Function {
    code: [u32; 8],
    seen: u32,
}

impl Function {
    const WORDS: usize = 9;
    /// Whether it has no code of its own.
    pub fn is_moved(&self) -> bool {
        self.seen & SEEN == 0
    }
}

/// What the words of a module's functions are made of.
#[derive(Default)]
pub struct Facts {
    all: [u32; 8],
    imported: u32,
    /// How many functions the outside knows, whose entries have the symbols after
    /// those of the functions (`selfhost/src/qbe/il.hd`).
    known: u32,
    /// By number, without the imports. None for a module whose functions are not
    /// kept apart.
    pub functions: Vec<Function>,
}

/// Of each function that is no import, the hash of its code with what it names, and
/// what its locations count from.
pub fn codes(program: Program<'_>) -> Result<Vec<([u32; 8], u32)>> {
    let refers = program.rows::<3>(REFERS)?.len();
    let mut next = 0;
    let codes = program.rows(CODES)?.map(|[at, size, place, names]| {
        let count = if names == WASM { 0 } else { names };
        let code = program.slice(CODE, at, size)?;
        let rows = program.slice(REFERS, next * 12, count.checked_mul(12).ok_or_else(cut)?)?;
        next += count;
        let hash = Sha256::new()
            .chain_update(names.to_le_bytes())
            .chain_update(size.to_le_bytes())
            .chain_update(code)
            .chain_update(rows);
        Ok((hash_of(hash), place))
    });
    let codes = codes.collect::<Result<Vec<_>>>()?;
    if next as usize == refers {
        Ok(codes)
    } else {
        Err(cut())
    }
}

impl Facts {
    /// Of the stage's answer to `e`, for a module of these codes.
    pub fn of(answer: &[u32], codes: &[([u32; 8], u32)], imported: u32, known: u32) -> Facts {
        let split = answer.len().checked_sub(codes.len()).filter(|all| *all > 0);
        let Some((all, seen)) = split.map(|all| answer.split_at(all)) else {
            return Facts::default();
        };
        let mut hash = Sha256::new();
        for word in all {
            hash.update(word.to_le_bytes());
        }
        let function = |(&(code, _), &seen): (&([u32; 8], u32), &u32)| Function { code, seen };
        Facts {
            all: hash_of(hash),
            imported,
            known,
            functions: codes.iter().zip(seen).map(function).collect(),
        }
    }

    pub fn write(&self, out: &mut Vec<u32>) {
        out.extend([self.imported, self.known]);
        out.push(u32::try_from(self.functions.len()).expect("a module below 4 GiB"));
        out.extend(self.all);
        for function in &self.functions {
            out.extend(function.code);
            out.push(function.seen);
        }
    }

    pub fn read(from: &mut &[u32]) -> Option<Facts> {
        let &[imported, known, count] = first(from, 3)?.as_array()?;
        let all = *first(from, 8)?.as_array()?;
        let rows = first(from, count.checked_mul(Function::WORDS as u32)?)?;
        let function = |&[code @ .., seen]: &[u32; Function::WORDS]| Function { code, seen };
        Some(Facts {
            all,
            imported,
            known,
            functions: rows.as_chunks().0.iter().map(function).collect(),
        })
    }

    /// Which of `units`, the code of the module that these facts are of, is the code of
    /// a function of the module `now` too, and its place there: by the function's number
    /// without the imports. `codes` are of `now`.
    pub fn still(
        &self,
        units: Vec<(Key, Place)>,
        now: &Facts,
        codes: &[([u32; 8], u32)],
    ) -> Vec<Option<(Key, Place)>> {
        let mut still: Vec<Option<(Key, Place)>> =
            std::iter::repeat_with(|| None).take(codes.len()).collect();
        if self.functions.is_empty() || (self.all, self.imported) != (now.all, now.imported) {
            return still;
        }
        // For each function that is no import, by its number: whether its callers
        // see what they saw, and whether all of it is as it was.
        let own = |symbol: u32| symbol.checked_sub(self.imported).map(|own| own as usize);
        let pair = |own: usize| Some((self.functions.get(own)?, now.functions.get(own)?));
        let seen = |own| pair(own).is_some_and(|(old, new)| old.seen == new.seen);
        let same = |own| pair(own).is_some_and(|(old, new)| old == new);
        let of_old = self.imported + self.functions.len() as u32;
        let of_now = now.imported + now.functions.len() as u32;
        for (key, mut place) in units {
            let Some(function) = place.symbols.first().copied().and_then(own) else {
                continue;
            };
            let inside = |site: &super::qbe::Site| own(site.func).is_some_and(same);
            if !same(function) || !place.sites.iter().all(inside) {
                continue;
            }
            // A function keeps its symbol, and a request of the engine comes after
            // all functions and entries, which only the code between has.
            let symbols = place.symbols.iter().map(|&symbol| match own(symbol) {
                None => Some(symbol),
                // What the function names is as it was.
                _ if symbol & DATA != 0 => Some(symbol),
                Some(k) if symbol < of_old => seen(k).then_some(symbol),
                _ => (symbol - of_old)
                    .checked_sub(self.known)
                    .map(|request| of_now + now.known + request),
            });
            let Some(symbols) = symbols.collect::<Option<Vec<_>>>() else {
                continue;
            };
            place.symbols = symbols;
            place.body = codes[function].1;
            for site in &mut place.sites {
                site.body = codes[(site.func - self.imported) as usize].1;
            }
            still[function] = Some((key, place));
        }
        still
    }
}
