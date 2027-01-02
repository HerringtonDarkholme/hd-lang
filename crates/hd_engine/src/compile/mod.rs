//! A module to machine code, which a program in hd makes (`selfhost/src/native`).
//! Here is how that program gets its own code: of the words that it has of itself,
//! through QBE and a link.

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
/// The place of a function whose body is in place of the one call of it, and of the
/// entry of an import that is no method of a C library.
pub const NOWHERE: u32 = u32::MAX;
/// Words per inlined-site row in an image's `SITES` table.
pub const SITE_WORDS: usize = 4;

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
    /// How many threads compile, at most.
    pub threads: usize,
}

#[cfg(feature = "compiler")]
mod builder {
    use hd_base::SliceSort as _;

    use super::meta::{Meta, bad};
    use super::qbe::{self, Loc, Site};
    use super::units::{Unit, units};
    use super::{FRAMED, INLINED, NO_LOC, NOWHERE};
    use crate::Result;

    /// The code of a module, which runs at any address.
    #[derive(Default)]
    pub struct Code {
        /// The functions' code, then the constants.
        pub image: Vec<u8>,
        /// Where the constants start.
        pub text: u32,
        /// Where each function is, the imports first, then where the last ends.
        pub funcs: Vec<u32>,
        /// Where the code is by which the host calls each function that the outside
        /// knows, or [`NOWHERE`].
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

    /// What a module is compiled to.
    pub struct Compiled {
        /// Its program without the code.
        pub rest: Vec<u8>,
        pub meta: Meta,
        pub code: Code,
    }

    /// Stack size of a thread that runs QBE, whose passes are iterative.
    const STACK: usize = 4 << 20;

    /// Compiles the words of a module's glue and functions, which came with it.
    pub fn of_words(meta: &Meta, parts: &[Vec<u32>]) -> Result<Code> {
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
        link(meta, &made?.into_iter().flatten().collect::<Vec<_>>())
    }

    /// Marker `Odbgloc` base emitted by `selfhost/src/qbe/func.hd` right before
    /// `Jhlt` (`TRAP_LOC | trap_code`). Fits in QBE's
    /// 29-bit `Odbgloc` payload (`< 0x2000_0000`).
    const TRAP_LOC: u32 = 0x1FFF_FF00;
    const TRAP_LOC_END: u32 = TRAP_LOC + 32;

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
    /// all constants.
    fn link(meta: &Meta, units: &[Unit]) -> Result<Code> {
        let mut code = Code::default();
        // By symbol (`selfhost/src/qbe/il.hd`): the functions, the entries, of which
        // an import has none but where it is a C library's method, then `GO_ON`.
        let functions = meta.functions as usize;
        let mut places = vec![NOWHERE; functions + meta.known.len() + 1];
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
                    (place.symbols.get(symbol.id as usize))
                        .and_then(|symbol| places.get(*symbol as usize))
                        .filter(|place| **place != NOWHERE)
                        .copied()
                        .ok_or_else(unknown)?
                } else {
                    symbol.offset
                        + match symbol.section {
                            qbe::RODATA => rodata,
                            qbe::COLD => colds[k],
                            _ => texts[k],
                        }
                };
                let from = if relocation.cold { &colds } else { &texts };
                let at = (from[k] + relocation.offset) as usize;
                crate::arch::apply_relocation(
                    &mut code.image,
                    at,
                    to as usize,
                    relocation.add,
                    relocation.kind,
                )?;
            }
        }
        code.frames.sort_stable_by_key(|frame| frame.offset);
        code.entries = places[functions..][..meta.known.len()].to_vec();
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
pub use builder::{Code, Compiled, of_words};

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
