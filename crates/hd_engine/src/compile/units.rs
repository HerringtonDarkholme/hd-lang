//! The code of each function by itself, which the link gives its place.

use super::qbe::{self, Object, Site};
use crate::{Error, Result};

/// What puts a function's code in its module (`Il.place` in
/// `selfhost/src/qbe/il.hd`).
pub struct Place {
    /// Where the body is in the Wasm, which the code's locations count from.
    pub body: u32,
    /// How many locations are of bodies in place of calls, and those bodies.
    pub inlined: u32,
    pub sites: Vec<Site>,
    /// The number in the module of each of the code's symbols.
    pub symbols: Vec<u32>,
}

/// A function's code, and where it goes.
pub struct Unit {
    pub object: Object,
    pub place: Place,
}

/// The first of some numbers, unless there are too few.
fn first<'a>(words: &mut &'a [u32], count: u32) -> Option<&'a [u32]> {
    words.split_off(..count as usize)
}

impl Place {
    fn read(from: &mut &[u32]) -> Option<Place> {
        let &[body, inlined, symbols, sites] = first(from, 4)?.as_array()?;
        Some(Place {
            body,
            inlined,
            symbols: first(from, symbols)?.to_vec(),
            sites: Site::all(first(from, sites.checked_mul(Site::WORDS as u32)?)?),
        })
    }
}

/// Takes an answer of the translation apart: the words of each function, which
/// are an input of QBE, and its place.
fn functions(mut answer: &[u32]) -> Option<Vec<(&[u32], Place)>> {
    let mut functions = Vec::new();
    while !answer.is_empty() {
        // Two words are before a function's record, whose second is its length
        // (`vendor/qbe/qbe.h`).
        let length = answer.get(3)?.checked_add(2)?;
        let il = first(&mut answer, length)?;
        functions.push((il, Place::read(&mut answer)?));
    }
    Some(functions)
}

/// The code that QBE makes of an answer's functions.
pub fn units(answer: &[u32]) -> Result<Vec<Unit>> {
    let functions =
        functions(answer).ok_or_else(|| Error::msg("the translation's answer is cut"))?;
    (functions.into_iter())
        .map(|(il, place)| {
            let object = qbe::compile(il)?;
            Ok(Unit { object, place })
        })
        .collect()
}
