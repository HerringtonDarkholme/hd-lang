//! A module to machine code, which a program in hd makes (`selfhost/src/native`).
//! Here are the check of a module that hd did not link, and how that program gets its own
//! code: of the words that it has of itself, through QBE and a link.

#[cfg(feature = "compiler")]
mod maker;
pub mod meta;
pub mod program;
#[cfg(feature = "compiler")]
pub mod qbe;
#[cfg(feature = "compiler")]
mod units;

/// A bit of a location word, for code of a function that has made its frame.
pub const FRAMED: u32 = 0x8000_0000;
/// The rest of a location word of code that has no location.
pub const NO_LOC: u32 = 0x7FFF_FFFF;
/// The least number of an instruction in place of a call.
pub const INLINED: u32 = 0x1000_0000;
/// Words per inlined-site row in an image's `SITES` table.
pub const SITE_WORDS: usize = 4;

/// The bit of a symbol's number that is the offset of static data that never changes
/// (`selfhost/src/qbe/il.hd`).
#[cfg(feature = "compiler")]
pub const DATA: u32 = 1 << 31;

#[cfg(all(test, feature = "compiler"))]
pub use maker::own_words;
#[cfg(feature = "compiler")]
pub use maker::{StageFiles, image_of, keep_stage};

/// The choices that a module's code depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Whether code looks if it should stop.
    pub epochs: bool,
    /// Whether code counts the instructions that it runs.
    pub counts: bool,
    /// Whether code records how often each part of it runs.
    pub records: bool,
    /// Whether hd's own link wrote the module for this engine: then its section
    /// [`PROGRAM`] has the program, whose functions are not in Wasm.
    pub linked: bool,
    /// How many threads compile, at most.
    pub threads: usize,
}

#[cfg(feature = "compiler")]
mod builder {
    use std::ops::Range;
    use std::sync::{Mutex, PoisonError};

    use hd_base::SliceSort as _;
    use wasmparser::{
        BinaryReader, FuncToValidate, FuncValidatorAllocations, FunctionBody, Parser, Payload,
        ValidPayload, Validator, ValidatorResources, WasmFeatures,
    };

    use super::DATA;
    use super::meta::{Meta, bad};
    use super::program::{self, Program};
    use super::qbe::{self, Loc, Site};
    use super::units::{Unit, units};
    use super::{FRAMED, INLINED, NO_LOC};
    use crate::Result;
    use crate::layout::{EVERY_REQUEST, Layout};

    /// The section with the program of a module for this engine
    /// (`selfhost/src/link/write.hd`). Of Wasm's sections it has only those that a
    /// host reads.
    const PROGRAM: &str = "hd.program";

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
        /// The parts of functions that seldom run, which come after all functions.
        pub colds: Vec<Cold>,
        pub locs: Vec<Loc>,
        /// The bodies in place of calls, by place.
        pub sites: Vec<Site>,
        /// Of all code, in the order of the offsets.
        pub frames: Vec<Frame>,
        /// Sorted `(pc_offset, trap_code)` entries for PC-indexed hardware trap
        /// decoding (`ud2` on x86-64).
        pub traps: Box<[(u32, u8)]>,
    }

    /// How far the return address is from the stack pointer in the code from
    /// `offset` on that is [`FRAMED`].
    #[derive(Clone, Copy, Debug)]
    pub struct Frame {
        pub offset: u32,
        pub size: u32,
    }

    /// Where the part of a function that seldom runs starts.
    #[derive(Clone, Copy, Debug)]
    pub struct Cold {
        pub offset: u32,
        pub func: u32,
    }

    /// How many bytes of functions a thread takes at once: enough that asking for
    /// them costs nothing beside them, and few enough that threads share a module.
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

    /// Whether hd's own link wrote the module `wasm` for this engine.
    ///
    /// cost: a step for each section and each function.
    pub fn has_program(wasm: &[u8]) -> bool {
        Parser::new(0).parse_all(wasm).any(
            |part| matches!(part, Ok(Payload::CustomSection(section)) if section.name() == PROGRAM),
        )
    }

    /// Checks all of `wasm` but its functions' code, which it cuts into parts.
    fn parts(wasm: &[u8]) -> Result<Vec<Part>> {
        let mut validator = Validator::new_with_features(features());
        let mut parts: Vec<Part> = Vec::new();
        if wasm.len() >= INLINED as usize {
            return Err(bad("the module is too large"));
        }
        for payload in Parser::new(0).parse_all(wasm) {
            let payload = payload.map_err(bad)?;
            if let ValidPayload::Func(check, body) = validator.payload(&payload).map_err(bad)? {
                let body = place_of(&body.range());
                if parts.last().is_none_or(|part| part.size >= PART) {
                    parts.push(Part::default());
                }
                if let Some(part) = parts.last_mut() {
                    part.size += body.len();
                    part.checks.push((check, body));
                }
            }
        }
        Ok(parts)
    }

    /// Some functions that follow one another.
    #[derive(Default)]
    struct Part {
        /// How many bytes their bodies are.
        size: usize,
        /// The checks of each, and where its body is.
        checks: Vec<(FuncToValidate<ValidatorResources>, Range<usize>)>,
    }

    impl Part {
        /// Checks its functions.
        fn validate(self, wasm: &[u8]) -> Result<()> {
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

    fn place_of(range: &Range<u64>) -> Range<usize> {
        range.start as usize..range.end as usize
    }

    /// What a module is compiled to.
    pub struct Compiled {
        /// Its program without the code.
        pub rest: Vec<u8>,
        pub layout: Layout,
        pub code: Code,
    }

    /// Checks all of `wasm`, a module that hd's own link did not write, before hd
    /// makes its code.
    pub fn check(wasm: &[u8]) -> Result<()> {
        let parts = parts(wasm)?;
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let others = cores.min(parts.len()).saturating_sub(1);
        let left = Mutex::new(parts.into_iter());
        let check = || {
            loop {
                // Its own statement, so that others take parts meanwhile.
                let Some(part) = left.lock().unwrap_or_else(PoisonError::into_inner).next() else {
                    return Ok(());
                };
                part.validate(wasm)?;
            }
        };
        std::thread::scope(|scope| {
            // cost: a thread for each core, at most one for each part.
            let others: Vec<_> = (0..others).map(|_| scope.spawn(check)).collect();
            others.into_iter().fold(check(), |checked, other| {
                let other = other.join().unwrap_or_else(|_| Err(bad("a check stopped")));
                checked.and(other)
            })
        })
    }

    /// Stack size of a thread that runs QBE, whose passes are iterative.
    const STACK: usize = 4 << 20;

    /// Compiles the words of a module's glue and functions, which came with it;
    /// `rest` is its program.
    pub fn of_words(meta: &Meta, rest: &[u8], parts: &[Vec<u32>]) -> Result<Code> {
        let made = std::thread::scope(|scope| {
            let threads = parts
                .iter()
                .map(|part| {
                    let builder = std::thread::Builder::new().stack_size(STACK);
                    builder.spawn_scoped(scope, move || units(part))
                })
                .collect::<std::io::Result<Vec<_>>>()?;
            let join = |thread: std::thread::ScopedJoinHandle<'_, _>| {
                thread.join().map_err(|_| bad("QBE stopped"))?
            };
            threads
                .into_iter()
                .map(join)
                .collect::<Result<Vec<Vec<Unit>>>>()
        });
        link(
            meta,
            Program::of(rest)?,
            &made?.into_iter().flatten().collect::<Vec<_>>(),
        )
    }

    /// Marker `Odbgloc` base emitted by `selfhost/src/qbe/func.hd` right before
    /// `Jhlt` in native OS-memory mode (`TRAP_LOC | trap_code`). Fits in QBE's
    /// 29-bit `Odbgloc` payload (`< 0x2000_0000`).
    const TRAP_LOC: u32 = 0x1FFF_FF00;
    const TRAP_LOC_END: u32 = TRAP_LOC + 32;

    /// The place of a function whose body is in place of the one call of it.
    const NOWHERE: u32 = u32::MAX;

    /// Those of a function's bodies in place of calls that code is still of, or
    /// whose own calls have such a body. QBE leaves no code of many a small one.
    ///
    /// Cost: O(log sites) a location and a body.
    pub(super) fn named<'a>(
        object: &qbe::Object,
        sites: &'a [Site],
    ) -> impl Iterator<Item = &'a Site> {
        let mut named = vec![false; sites.len()];
        // The bodies' places are in their order, and a body comes after the one
        // that calls it.
        let of = |wasm: u32| match wasm & !FRAMED {
            NO_LOC | 0..INLINED | TRAP_LOC..TRAP_LOC_END => None,
            wasm => sites
                .partition_point(|site| site.place <= wasm)
                .checked_sub(1),
        };
        for loc in object.locs.iter().chain(&object.cold_locs) {
            if let Some(k) = of(loc.wasm) {
                named[k] = true;
            }
        }
        for k in (0..sites.len()).rev() {
            if named[k]
                && let Some(caller) = of(sites[k].caller)
            {
                named[caller] = true;
            }
        }
        sites
            .iter()
            .zip(named)
            .filter_map(|(site, named)| named.then_some(site))
    }

    /// Puts the functions after one another: all code, then all that seldom runs,
    /// so that code which runs shares its pages and cache lines with no other, then
    /// all constants. The static data of `rest` comes before it in an image.
    fn link(meta: &Meta, rest: Program<'_>, units: &[Unit]) -> Result<Code> {
        let mut code = Code::default();
        // By symbol (`selfhost/src/qbe/il.hd`): the functions, the entries, of which
        // the imports have none, then the requests.
        let functions = meta.functions as usize;
        let data = rest.before_end(program::BYTES)?;
        let mut places = vec![NOWHERE; functions + meta.known.len() + EVERY_REQUEST.len()];
        let add = |code: &mut Code, bytes: &[u8], to: u32| {
            let at = align(&mut code.image, crate::arch::CODE_PAD, to)?;
            code.image.extend(bytes);
            Ok::<_, crate::Error>(at)
        };
        let texts: Vec<u32> = (units.iter())
            .map(|unit| add(&mut code, &unit.object.text, unit.object.align))
            .collect::<Result<_>>()?;
        let hot = align(&mut code.image, crate::arch::CODE_PAD, 16)?;
        let colds: Vec<u32> = (units.iter())
            .map(|unit| add(&mut code, &unit.object.cold, 16))
            .collect::<Result<_>>()?;
        code.text = align(&mut code.image, crate::arch::CODE_PAD, 16)?;
        // Where the places of each function's bodies in place of calls start:
        // after those of the functions before it.
        let mut inlined = Vec::with_capacity(units.len());
        let mut next = 0u32;
        for unit in units {
            inlined.push(next);
            next = (next.checked_add(unit.place.inlined))
                .filter(|places| *places < TRAP_LOC - INLINED)
                .ok_or_else(|| bad("the module is too large"))?;
        }
        let wasm = |k: usize, wasm: u32| match wasm & !FRAMED {
            NO_LOC => wasm,
            0..INLINED => wasm + units[k].place.body,
            _ => wasm + inlined[k],
        };
        let mut traps: Vec<(u32, u8)> = Vec::new();
        let mut locate = |k: usize, at: u32, locs: &[Loc]| {
            for loc in locs {
                let raw = loc.wasm & !FRAMED;
                if (TRAP_LOC..TRAP_LOC_END).contains(&raw) {
                    let pc_off = loc.offset + at;
                    let trap_code = (raw - TRAP_LOC) as u8;
                    traps.push((pc_off, trap_code));
                    continue;
                }
                code.locs.push(Loc {
                    offset: loc.offset + at,
                    wasm: wasm(k, loc.wasm),
                });
            }
        };
        for (k, unit) in units.iter().enumerate() {
            locate(k, texts[k], &unit.object.locs);
        }
        for (k, unit) in units.iter().enumerate() {
            locate(k, colds[k], &unit.object.cold_locs);
        }
        code.traps = traps.into_boxed_slice();
        let unknown = || bad("an unknown symbol");
        for (k, Unit { object, place, .. }) in units.iter().enumerate() {
            code.sites
                .extend(named(object, &place.sites).map(|site| Site {
                    place: wasm(k, site.place),
                    caller: wasm(k, site.caller),
                    ..*site
                }));
            for symbol in &object.symbols {
                let base = match symbol.section {
                    qbe::TEXT => Some(texts[k]),
                    qbe::COLD => Some(colds[k]),
                    _ => None,
                };
                if let Some(base) = base {
                    code.frames.push(Frame {
                        offset: base + symbol.offset,
                        size: symbol.frame,
                    });
                }
                let of = || (place.symbols.get(symbol.id as usize)).ok_or_else(unknown);
                if symbol.global && symbol.section != qbe::UNDEFINED {
                    let place = places.get_mut(*of()? as usize).ok_or_else(unknown)?;
                    *place = texts[k] + symbol.offset;
                } else if symbol.section == qbe::COLD {
                    code.colds.push(Cold {
                        offset: colds[k] + symbol.offset,
                        func: *of()?,
                    });
                }
            }
        }
        for (k, Unit { object, place, .. }) in units.iter().enumerate() {
            let rodata = align(&mut code.image, 0, 16)?;
            code.image.extend(&object.rodata);
            for relocation in &object.relocations {
                let symbol = &object.symbols[relocation.symbol as usize];
                let to = if symbol.global {
                    let number = *(place.symbols.get(symbol.id as usize)).ok_or_else(unknown)?;
                    if number & DATA != 0 {
                        data + i64::from(number & !DATA)
                    } else {
                        let place = places.get(number as usize).copied();
                        place
                            .filter(|at| *at != NOWHERE)
                            .ok_or_else(unknown)?
                            .into()
                    }
                } else {
                    i64::from(symbol.offset)
                        + i64::from(match symbol.section {
                            qbe::RODATA => rodata,
                            qbe::COLD => colds[k],
                            _ => texts[k],
                        })
                };
                let from = if relocation.cold { &colds } else { &texts };
                let at = (from[k] + relocation.offset) as usize;
                crate::arch::apply_relocation(
                    &mut code.image,
                    at,
                    to,
                    relocation.add,
                    relocation.kind,
                )?;
            }
        }
        code.frames.sort_stable_by_key(|frame| frame.offset);
        code.entries =
            places[functions..][..meta.known.len()][meta.imported_funcs as usize..].to_vec();
        places.truncate(functions);
        // An address is of the last function that starts at it or before it, which
        // is none of these.
        let mut next = hot;
        for place in places.iter_mut().rev() {
            if *place == NOWHERE {
                *place = next;
            }
            next = *place;
        }
        code.funcs = places;
        Ok(code)
    }

    /// Pads `image` for what comes next at a multiple of `to`, and says where that
    /// starts.
    fn align(image: &mut Vec<u8>, with: u8, to: u32) -> Result<u32> {
        let to = to.max(16) as usize;
        image.resize(image.len().next_multiple_of(to), with);
        u32::try_from(image.len()).map_err(bad)
    }
}
#[cfg(feature = "compiler")]
pub use builder::{Code, Compiled, check, has_program, of_words};

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::builder::named;
    use super::qbe::{Loc, Site};
    use super::*;

    #[test]
    fn a_body_keeps_its_row_while_code_is_of_it_or_of_a_call_in_it() {
        let site = |place: u32, caller: u32| Site {
            place: INLINED + place,
            body: 0,
            func: place,
            caller,
        };
        // The third is in the first, and the fourth in the second.
        let sites = [
            site(0, 7),
            site(10, 9),
            site(20, INLINED + 3),
            site(30, INLINED + 12),
            site(40, 11),
        ];
        let loc = |wasm| Loc { offset: 0, wasm };
        let object = qbe::Object {
            locs: vec![loc(5), loc(NO_LOC), loc((INLINED + 29) | FRAMED)],
            cold_locs: vec![loc(INLINED + 40)],
            ..Default::default()
        };
        let named: Vec<u32> = named(&object, &sites).map(|site| site.func).collect();
        assert_eq!(named, [0, 20, 40]);
    }
}
