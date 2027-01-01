//! The code of each function by itself, and the store that keeps it.
//!
//! What QBE makes of a function depends on its words alone, which say nothing
//! of where the function is (`selfhost/src/qbe/il.hd`). So the words' hash
//! finds the code in a store, whatever an edit moved, and the link gives it
//! its place each time. Cranelift's incremental cache does the same with a
//! function's stencil and its `FunctionParameters`.
//!
//! A store also has which code its last module was linked of: that module is
//! neither checked nor translated again. Of another, only what differs is
//! (`kept.rs`).
//!
//! cost: a hash of the words, which are some 20 bytes an instruction, and a
//! copy of the code. QBE takes about twenty times as long as the rest.

use std::sync::mpsc::{Receiver, Sender, channel};

use sha2::{Digest as _, Sha256};

use super::kept::Facts;
use super::qbe::{self, Loc, Object, Relocation, Site, Symbol};
use super::translate::words;
use crate::{CodeStore, Error, Result};

/// The hash of a function's words and of what else its code depends on. A
/// module may be a stranger's, so nobody may make two functions of one key.
#[derive(Clone, Copy, Default)]
pub struct Key([u32; 8]);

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

/// A function's code, and where it goes. The key is zeros without a store.
pub struct Unit {
    pub key: Key,
    pub object: Object,
    pub place: Place,
}

/// What the translation makes of a module.
pub struct Translated {
    /// The program without its code, which is whole words.
    pub rest: Vec<u8>,
    /// The places in the instance's part of the heap.
    pub places: Box<[i32]>,
    /// The code of all functions.
    pub units: Vec<Unit>,
    /// What the words of the functions are made of, for a store.
    pub facts: Facts,
}

/// What a store has of its last module, if an edit made this one of it.
pub struct Before {
    pub facts: Facts,
    pub units: Vec<(Key, Place)>,
}

/// The last module of a store.
pub enum Last {
    /// It is the same.
    Same(Translated),
    Other(Before),
}

/// The first of some numbers, unless there are too few.
pub fn first<'a>(words: &mut &'a [u32], count: u32) -> Option<&'a [u32]> {
    words.split_off(..count as usize)
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// A length as a word. All that is of one module is below 4 GiB.
fn count(length: usize) -> u32 {
    u32::try_from(length).expect("a module below 4 GiB")
}

/// A whole hash, as words.
pub fn hash_of(hash: Sha256) -> [u32; 8] {
    let hash: [u8; 32] = hash.finalize().into();
    let (hash, _) = hash.as_chunks();
    std::array::from_fn(|k| u32::from_le_bytes(hash[k]))
}

impl Key {
    /// `engine` stands for the engine's version and its options.
    fn of(engine: u64, il: &[u32]) -> Key {
        let mut hash = Sha256::new();
        hash.update(engine.to_le_bytes());
        let mut buf = [0u8; 256];
        for chunk in il.chunks(buf.len() / 4) {
            for (dst, &word) in buf.as_chunks_mut::<4>().0.iter_mut().zip(chunk) {
                *dst = word.to_le_bytes();
            }
            hash.update(&buf[..chunk.len() * 4]);
        }
        Key(hash_of(hash))
    }
}

impl Place {
    fn write(&self, out: &mut Vec<u32>) {
        out.extend([self.body, self.inlined]);
        out.extend([self.symbols.len(), self.sites.len()].map(count));
        out.extend(&self.symbols);
        out.extend(self.sites.iter().flat_map(|site| site.words()));
    }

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

impl Object {
    fn write(&self) -> Vec<u8> {
        let sections = [&self.text, &self.cold, &self.rodata];
        let mut out: Vec<u32> = sections.iter().map(|bytes| count(bytes.len())).collect();
        let locs = [&self.locs, &self.cold_locs];
        out.push(self.align);
        out.extend([self.symbols.len(), self.relocations.len()].map(count));
        out.extend(locs.map(|locs| count(locs.len())));
        for symbol in &self.symbols {
            let kind = (symbol.section << 1) | u32::from(symbol.global);
            out.extend([symbol.id, kind, symbol.offset, symbol.frame]);
        }
        for relocation in &self.relocations {
            let from = (relocation.symbol << 1) | u32::from(relocation.cold);
            let add = relocation.add.cast_unsigned();
            out.extend([from, relocation.offset, relocation.kind.into()]);
            out.extend([add as u32, (add >> 32) as u32]);
        }
        for loc in locs.into_iter().flatten() {
            out.extend([loc.offset, loc.wasm]);
        }
        let mut out = bytes(&out);
        for section in sections {
            out.extend(section);
        }
        out
    }

    fn read(mut from: &[u8]) -> Option<Object> {
        fn all<const N: usize, T>(
            from: &mut &[u8],
            count: u32,
            of: impl Fn(&[u32; N]) -> T,
        ) -> Option<Vec<T>> {
            let numbers = words(from.split_off(..(count as usize).checked_mul(4 * N)?)?);
            Some(numbers.as_chunks().0.iter().map(of).collect())
        }
        let [
            text,
            cold,
            rodata,
            align,
            symbols,
            relocations,
            locs,
            cold_locs,
        ] = *all(&mut from, 1, |head: &[u32; 8]| *head)?.first()?;
        let symbols = all(&mut from, symbols, |&[id, kind, offset, frame]| Symbol {
            id,
            global: kind & 1 != 0,
            section: kind >> 1,
            offset,
            frame,
        })?;
        let relocations = all(&mut from, relocations, |&[of, offset, kind, low, high]| {
            Relocation {
                cold: of & 1 != 0,
                offset,
                add: (u64::from(low) | u64::from(high) << 32).cast_signed(),
                symbol: of >> 1,
                kind: kind as u16,
            }
        })?;
        let loc = |&[offset, wasm]: &[u32; 2]| Loc { offset, wasm };
        let [locs, cold_locs] = [all(&mut from, locs, loc)?, all(&mut from, cold_locs, loc)?];
        let mut section = |size: u32| Some(from.split_off(..size as usize)?.to_vec());
        Some(Object {
            text: section(text)?,
            align,
            cold: section(cold)?,
            rodata: section(rodata)?,
            symbols,
            relocations,
            locs,
            cold_locs,
        })
    }
}

/// What a thread that compiles asks of the store.
pub enum Ask {
    /// The code of some functions.
    Find(Vec<Key>, Sender<Vec<Option<Vec<u8>>>>),
    /// So many functions were translated.
    Translated(usize),
    Keep(Vec<(Key, Vec<u8>)>),
}

/// The way of a thread that compiles to the store, if there is one.
#[derive(Clone, Default)]
pub struct Asks(Option<(u64, Sender<Ask>)>);

impl Asks {
    /// Whether there is a store.
    pub fn is_some(&self) -> bool {
        self.0.is_some()
    }

    /// The code that the store has of each key. An end that is gone has none.
    pub fn find(&self, keys: Vec<Key>) -> Vec<Option<Vec<u8>>> {
        let count = keys.len();
        let mut found = Vec::new();
        if let Some((_, store)) = &self.0 {
            let (to, from) = channel();
            let _ = store.send(Ask::Find(keys, to));
            found = from.recv().unwrap_or_default();
        }
        found.resize(count, None);
        found
    }

    /// The code of the functions that are still as they were, by number, but for what
    /// the store has lost.
    pub fn still(&self, functions: Vec<Option<(Key, Place)>>) -> Vec<Option<Unit>> {
        let keys = functions.iter().flatten().map(|(key, _)| *key).collect();
        let mut found = self.find(keys).into_iter();
        let mut unit = |(key, place)| {
            let object = Object::read(&found.next()??)?;
            Some(Unit { key, object, place })
        };
        (functions.into_iter())
            .map(|function| function.and_then(&mut unit))
            .collect()
    }

    /// The code of an answer's functions, which QBE makes where the store has
    /// none.
    pub fn units(&self, answer: &[u32]) -> Result<Vec<Unit>> {
        let functions =
            functions(answer).ok_or_else(|| Error::msg("the translation's answer is cut"))?;
        let mut keys = vec![Key::default(); functions.len()];
        if let Some((engine, _)) = &self.0 {
            for (key, (il, _)) in keys.iter_mut().zip(&functions) {
                *key = Key::of(*engine, il);
            }
        }
        if let Some((_, store)) = &self.0 {
            let _ = store.send(Ask::Translated(keys.len()));
        }
        // cost: once for some 24 KiB of functions.
        let found = self.find(keys.clone());
        let mut new = Vec::new();
        let mut units = Vec::with_capacity(keys.len());
        for ((key, found), (il, place)) in keys.into_iter().zip(found).zip(functions) {
            let object = if let Some(object) = found.and_then(|code| Object::read(&code)) {
                object
            } else {
                let object = qbe::compile(il)?;
                if self.0.is_some() {
                    new.push((key, object.write()));
                }
                object
            };
            units.push(Unit { key, object, place });
        }
        if let Some((_, store)) = &self.0
            && !new.is_empty()
        {
            let _ = store.send(Ask::Keep(new));
        }
        Ok(units)
    }
}

/// A store, for the compile of one module.
pub struct Units<'a> {
    pub store: &'a mut dyn CodeStore,
    /// The engine's version and its options (`Engine::compatibility`).
    pub engine: u64,
    /// The module's hash, of the same strength as a [`Key`]: the code of one
    /// module must not be linked as that of another.
    pub module: [u8; 32],
}

impl Units<'_> {
    /// The way to the store for the threads that compile, and its other end,
    /// for [`Units::serve`].
    pub fn asks(&self) -> (Asks, Receiver<Ask>) {
        let (to, from) = channel();
        (Asks(Some((self.engine, to))), from)
    }

    fn find(&mut self, key: &Key) -> Option<&[u8]> {
        self.store.get(&bytes(&key.0))
    }

    /// Answers until no thread can ask any more.
    pub fn serve(&mut self, asked: &Receiver<Ask>) {
        for ask in asked {
            match ask {
                Ask::Find(keys, to) => {
                    // A thread that stopped waits for no answer.
                    let found = keys.iter().map(|key| self.find(key).map(<[u8]>::to_vec));
                    let _ = to.send(found.collect());
                }
                Ask::Translated(functions) => self.store.translated(functions),
                Ask::Keep(new) => {
                    for (key, code) in new {
                        self.store.insert(&bytes(&key.0), code);
                    }
                }
            }
        }
    }

    /// What was made of the module that the store saw last.
    pub fn last(&mut self) -> Option<Last> {
        let (hash, last) = self.store.last()?.split_first_chunk()?;
        let (engine, last) = last.split_first_chunk()?;
        if *engine != self.engine.to_le_bytes() {
            return None;
        }
        let is_same = *hash == self.module;
        let last = words(last);
        let mut last = &last[..];
        let [rest, places] = *first(&mut last, 2)?.as_array()?;
        let rest = first(&mut last, rest)?;
        let places = first(&mut last, places)?;
        let facts = Facts::read(&mut last)?;
        let mut units = Vec::new();
        while !last.is_empty() {
            let key = Key(*first(&mut last, 8)?.as_array()?);
            units.push((key, Place::read(&mut last)?));
        }
        if !is_same {
            return Some(Last::Other(Before { facts, units }));
        }
        let unit = |(key, place)| {
            Some(Unit {
                key,
                object: Object::read(self.find(&key)?)?,
                place,
            })
        };
        Some(Last::Same(Translated {
            rest: bytes(rest),
            places: places.iter().map(|place| place.cast_signed()).collect(),
            units: units.into_iter().map(unit).collect::<Option<_>>()?,
            facts,
        }))
    }

    /// Keeps the module as the last.
    pub fn keep(
        self,
        Translated {
            rest,
            places,
            units,
            facts,
        }: &Translated,
    ) {
        let mut out = vec![count(rest.len() / 4), count(places.len())];
        out.extend(words(rest));
        out.extend(places.iter().map(|place| place.cast_unsigned()));
        facts.write(&mut out);
        for unit in units {
            out.extend(unit.key.0);
            unit.place.write(&mut out);
        }
        let mut last = self.module.to_vec();
        last.extend(self.engine.to_le_bytes());
        last.extend(bytes(&out));
        self.store.set_last(last);
    }
}
