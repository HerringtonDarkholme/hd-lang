//! A module's import list (`cli.cap.total.needs`) and export names, read
//! from its sections alone, so they hold alike for a program built from
//! source and for a prebuilt module (`cli.cap.total.any-module`,
//! `cli.wasm.not-hd.detect`).

use std::borrow::Cow;

/// A reader over a module's bytes.
pub(crate) struct Bytes<'a> {
    pub(crate) b: &'a [u8],
    pub(crate) at: usize,
}

impl<'a> Bytes<'a> {
    pub(crate) fn byte(&mut self) -> Result<u8, String> {
        let v = *self.b.get(self.at).ok_or("the module ends early")?;
        self.at += 1;
        Ok(v)
    }

    /// An unsigned number, or the raw bits of the signed 33-bit heap type
    /// skipped by `val_type`. Both fit the shared 64-bit unsigned reader.
    pub(crate) fn leb(&mut self) -> Result<u64, String> {
        let start = self.at;
        hd_base::leb::get(self.b, &mut self.at, 64).ok_or_else(|| {
            if self.at - start < (u64::BITS as usize).div_ceil(7) {
                "the module ends early".to_owned()
            } else {
                "a number is too long".to_owned()
            }
        })
    }

    pub(crate) fn len(&mut self) -> Result<usize, String> {
        usize::try_from(self.leb()?).map_err(|e| e.to_string())
    }

    pub(crate) fn name_slice(&mut self) -> Result<&'a str, String> {
        let n = self.len()?;
        let end = self.at.checked_add(n).ok_or("a name is too long")?;
        let s = self.b.get(self.at..end).ok_or("the module ends early")?;
        self.at = end;
        std::str::from_utf8(s).map_err(|e| e.to_string())
    }

    pub(crate) fn name(&mut self) -> Result<String, String> {
        self.name_slice().map(str::to_owned)
    }

    /// A value type: one byte, or a reference type `(ref null? ht)`.
    fn val_type(&mut self) -> Result<(), String> {
        if matches!(self.byte()?, 0x63 | 0x64) {
            self.leb()?;
        }
        Ok(())
    }

    fn limits(&mut self) -> Result<(), String> {
        let flags = self.byte()?;
        self.leb()?;
        if flags & 1 != 0 {
            self.leb()?;
        }
        Ok(())
    }
}

/// A section of a Wasm module: its id, the module offset of its body, and
/// the body.
pub(crate) type Section<'a> = (u8, usize, &'a [u8]);

/// Each section of a Wasm module, in order.
pub(crate) fn all_sections(wasm: &[u8]) -> Result<Vec<Section<'_>>, String> {
    if wasm.get(..8) != Some(b"\0asm\x01\0\0\0") {
        return Err("not a Wasm module".to_owned());
    }
    let mut r = Bytes { b: wasm, at: 8 };
    let mut out = Vec::new();
    while r.at < wasm.len() {
        let id = r.byte()?;
        let size = r.len()?;
        let end = r.at.checked_add(size).ok_or("a section is too long")?;
        let body = wasm.get(r.at..end).ok_or("the module ends early")?;
        out.push((id, r.at, body));
        r.at = end;
    }
    Ok(out)
}

/// The body of each section of a Wasm module with id `want`, in order.
fn sections(wasm: &[u8], want: u8) -> Result<Vec<&[u8]>, String> {
    Ok(all_sections(wasm)?
        .into_iter()
        .filter(|s| s.0 == want)
        .map(|s| s.2)
        .collect())
}

/// Each import of a Wasm module, as (module, name), in order.
pub fn module_imports(wasm: &[u8]) -> Result<Vec<(String, String)>, String> {
    Ok(import_kinds(wasm)?
        .into_iter()
        .map(|(module, name, _)| (module, name))
        .collect())
}

/// Each import of a Wasm module, as (module, name, kind), in order; kind 0
/// is a function.
pub(crate) fn import_kinds(wasm: &[u8]) -> Result<Vec<(String, String, u8)>, String> {
    let mut out = Vec::new();
    for body in sections(wasm, 2)? {
        let mut r = Bytes { b: body, at: 0 };
        for _ in 0..r.len()? {
            let module = r.name()?;
            let name = r.name()?;
            let kind = r.byte()?;
            match kind {
                // A function: a type index.
                0x00 => {
                    r.leb()?;
                }
                // A tag: an attribute, then a type index.
                0x04 => {
                    r.byte()?;
                    r.leb()?;
                }
                0x01 => {
                    r.val_type()?;
                    r.limits()?;
                }
                0x02 => r.limits()?,
                0x03 => {
                    r.val_type()?;
                    r.byte()?;
                }
                k => return Err(format!("an import of unknown kind {k}")),
            }
            out.push((module, name, kind));
        }
    }
    Ok(out)
}

/// Facts discovered in a single zero-allocation validation pass over startup
/// metadata (`validate_startup_metadata`), letting callers skip absent custom
/// section decoders (`hd.capabilities`, `hd.c`, `hd.cycles`) at startup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartupSummary {
    pub has_init: bool,
    pub has_poll: bool,
    pub has_capabilities: bool,
    pub has_c_tables: bool,
    pub has_cycles: bool,
}

/// Validates Wasm framing, import entries, and export entries in one
/// zero-allocation pass, returning which optional startup sections and entry
/// exports are present.
///
/// cost: O(metadata bytes), zero heap allocations.
pub fn validate_startup_metadata(wasm: &[u8]) -> Result<StartupSummary, String> {
    if wasm.get(..8) != Some(b"\0asm\x01\0\0\0") {
        return Err("not a Wasm module".to_owned());
    }
    let mut r = Bytes { b: wasm, at: 8 };
    let mut summary = StartupSummary::default();
    while r.at < wasm.len() {
        let id = r.byte()?;
        let size = r.len()?;
        let end = r.at.checked_add(size).ok_or("a section is too long")?;
        let body = wasm.get(r.at..end).ok_or("the module ends early")?;
        r.at = end;
        match id {
            0 => {
                if let Ok(name) = (Bytes { b: body, at: 0 }).name_slice() {
                    match name {
                        "hd.capabilities" => summary.has_capabilities = true,
                        "hd.c" => summary.has_c_tables = true,
                        "hd.cycles" => summary.has_cycles = true,
                        _ => {}
                    }
                }
            }
            2 => {
                let mut ir = Bytes { b: body, at: 0 };
                for _ in 0..ir.len()? {
                    let _ = ir.name_slice()?;
                    let _ = ir.name_slice()?;
                    match ir.byte()? {
                        0x00 => {
                            ir.leb()?;
                        }
                        0x04 => {
                            ir.byte()?;
                            ir.leb()?;
                        }
                        0x01 => {
                            ir.val_type()?;
                            ir.limits()?;
                        }
                        0x02 => ir.limits()?,
                        0x03 => {
                            ir.val_type()?;
                            ir.byte()?;
                        }
                        k => return Err(format!("an import of unknown kind {k}")),
                    }
                }
            }
            7 => {
                let mut er = Bytes { b: body, at: 0 };
                for _ in 0..er.len()? {
                    match er.name_slice()? {
                        "hd.init" => summary.has_init = true,
                        "hd.poll" => summary.has_poll = true,
                        _ => {}
                    }
                    er.byte()?;
                    er.leb()?;
                }
            }
            _ => {}
        }
    }
    Ok(summary)
}

/// The name of each export of a Wasm module, in order.
pub fn module_exports(wasm: &[u8]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for body in sections(wasm, 7)? {
        let mut r = Bytes { b: body, at: 0 };
        for _ in 0..r.len()? {
            out.push(r.name()?);
            r.byte()?;
            r.leb()?;
        }
    }
    Ok(out)
}

/// The sections of `wasm` with an id of `ids`, and its custom ones `named`,
/// each its id and its body: what `selfhost/src/host_abi/sections.hd` reads.
///
/// cost: a step for each section, and the name of each custom one.
pub fn sections_of<'a>(
    wasm: &'a [u8],
    ids: &[u8],
    named: &[&str],
) -> Result<Vec<(u8, &'a [u8])>, String> {
    let is_named = |body| (Bytes { b: body, at: 0 }.name()).is_ok_and(|n| named.contains(&&*n));
    Ok(all_sections(wasm)?
        .into_iter()
        .filter(|&(id, _, body)| ids.contains(&id) || (id == 0 && is_named(body)))
        .map(|(id, _, body)| (id, body))
        .collect())
}

/// The section with the offsets in the module of its function bodies, for a
/// metadata projection, which has no code. Each offset is a delta from the one
/// before.
const CODE_STARTS: &str = "hd.code.starts";

/// The section with how many of C's functions come before the imports
/// (`selfhost/src/link/write.hd`).
const C_FUNCTIONS: &str = "hd.c.functions";

/// A section of [`line_sections`]: its id and its body, which is made there
/// when the module has no such section.
type LineSection<'a> = (u8, Cow<'a, [u8]>);

/// What `selfhost/src/diag/line_table.hd` reads of a module: its imports, the
/// custom sections `named`, and where its function bodies start.
///
/// cost: a step for each section and each function body.
pub fn line_sections<'a>(wasm: &'a [u8], named: &[&str]) -> Result<Vec<LineSection<'a>>, String> {
    let named = [named, &[CODE_STARTS, C_FUNCTIONS]].concat();
    let mut out: Vec<_> = (sections_of(wasm, &[2], &named)?.into_iter())
        .map(|(id, body)| (id, Cow::Borrowed(body)))
        .collect();
    for (id, at, body) in all_sections(wasm)? {
        if id == 10 {
            out.push((0, Cow::Owned(code_starts(at, body)?)));
        }
    }
    Ok(out)
}

/// The section [`CODE_STARTS`] of the code section `body`, which is at `base`
/// of its module. Only body headers are read; instructions are skipped in
/// constant time.
fn code_starts(base: usize, body: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = Bytes { b: body, at: 0 };
    let mut out = Vec::new();
    hd_base::leb::put(&mut out, CODE_STARTS.len() as u64);
    out.extend_from_slice(CODE_STARTS.as_bytes());
    let count = reader.len()?;
    hd_base::leb::put(&mut out, count as u64);
    let mut previous = 0;
    for _ in 0..count {
        let size = reader.len()?;
        let start = base + reader.at;
        // Length-prefixed bodies have strictly increasing starts.
        hd_base::leb::put(&mut out, (start - previous) as u64);
        previous = start;
        reader.at = (reader.at.checked_add(size))
            .filter(|end| *end <= body.len())
            .ok_or("a function body ends after the code section")?;
    }
    Ok(out)
}

/// The section with the program of a module for hd's own engine
/// (`selfhost/src/link/write.hd`), which has no code section.
const PROGRAM: &str = "hd.program";

/// Custom sections that are only needed on a panic trace or profile naming,
/// never during normal module loading or startup. Placed after startup
/// sections in native artifacts so startup reads only the first part.
const COLD_SECTIONS: &[&str] = &[
    C_FUNCTIONS,
    CODE_STARTS,
    "hd.lines",
    "hd.positions",
    "hd.names",
    "name",
];

/// The import/export descriptions and custom metadata of `wasm`, split into
/// `(startup, cold)`. `startup` begins with the Wasm header and holds imports,
/// exports and non-debug custom sections; `cold` holds raw section bytes for
/// panic positions and symbol tables (`hd.code.starts`, `hd.lines`,
/// `hd.positions`, `hd.names`, `name`). Concatenating `startup` and `cold`
/// yields the complete Wasm metadata projection.
/// Cost: one section-header walk and copies of retained sections only.
pub(crate) fn metadata_projection_parts(wasm: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let sections = all_sections(wasm)?;
    let mut startup = wasm[..8].to_vec();
    let mut cold = Vec::new();
    let mut start = 8;
    for (id, at, body) in sections {
        let end = at + body.len();
        if matches!(id, 2 | 7) {
            startup.extend_from_slice(&wasm[start..end]);
        } else if id == 0 {
            let name = (Bytes { b: body, at: 0 }).name().unwrap_or_default();
            if COLD_SECTIONS.contains(&name.as_str()) {
                cold.extend_from_slice(&wasm[start..end]);
            } else if name != PROGRAM {
                startup.extend_from_slice(&wasm[start..end]);
            }
        } else if id == 10 {
            let starts = code_starts(at, body)?;
            cold.push(0);
            hd_base::leb::put(&mut cold, starts.len() as u64);
            cold.extend(starts);
        }
        start = end;
    }
    Ok((startup, cold))
}

/// The import/export descriptions and custom metadata of `wasm`, without
/// function bodies or data. This is a metadata projection, never runnable
/// Wasm. Native artifacts use the same host and frame readers as Wasm.
/// Cost: one section-header walk and copies of retained sections only.
pub fn metadata_projection(wasm: &[u8]) -> Result<Vec<u8>, String> {
    let (mut startup, cold) = metadata_projection_parts(wasm)?;
    startup.extend_from_slice(&cold);
    Ok(startup)
}

/// Takes the custom section `name` out of `wasm`, if it has one.
///
/// cost: a step for each section, and a move of what comes after.
pub fn cut_section(wasm: &mut Vec<u8>, name: &str) {
    let Ok(sections) = all_sections(wasm) else {
        return;
    };
    let mut start = 8;
    for (id, at, body) in sections {
        let end = at + body.len();
        if id == 0 && (Bytes { b: body, at: 0 }).name().is_ok_and(|n| n == name) {
            wasm.drain(start..end);
            return;
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        cut_section, line_sections, metadata_projection, module_exports, module_imports,
        sections_of,
    };

    #[test]
    fn shared_integer_reader_keeps_heap_types_and_decode_errors() {
        for bytes in [
            &[0x64, 0x6e][..],
            &[0x64, 0x81, 0x80, 0x80, 0x80, 0x00],
            &[0x64, 0xff, 0xff, 0xff, 0xff, 0x0f],
        ] {
            let mut r = super::Bytes { b: bytes, at: 0 };
            assert!(r.val_type().is_ok());
            assert_eq!(r.at, bytes.len());
        }
        let mut r = super::Bytes { b: &[0x80], at: 0 };
        assert_eq!(r.leb(), Err("the module ends early".to_owned()));
        let mut r = super::Bytes {
            b: &[0xff; 10],
            at: 0,
        };
        assert_eq!(r.leb(), Err("a number is too long".to_owned()));
        let mut bytes = vec![0xff; 9];
        bytes.push(1);
        let mut r = super::Bytes { b: &bytes, at: 0 };
        assert_eq!(r.leb(), Ok(u64::MAX));
    }

    /// A module that imports `hd:Console.write_sync` (a function), a
    /// memory and a global, by hand.
    #[test]
    fn reads_the_import_section() {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        // A custom section first, skipped.
        m.extend([0, 3, 1, b'x', 9]);
        let mut body = vec![3];
        for (module, name, desc) in [
            ("hd:Console", "write_sync", &[0u8, 0][..]),
            ("env", "mem", &[2, 1, 1, 2][..]),
            ("env", "g", &[3, 0x64, 0x6e, 0][..]),
        ] {
            body.push(u8::try_from(module.len()).expect("len"));
            body.extend(module.bytes());
            body.push(u8::try_from(name.len()).expect("len"));
            body.extend(name.bytes());
            body.extend(desc);
        }
        m.push(2);
        m.push(u8::try_from(body.len()).expect("len"));
        m.extend(body);
        let imports = module_imports(&m).expect("imports");
        assert_eq!(imports.len(), 3);
        assert_eq!(imports[0].0, "hd:Console");
        assert!(module_imports(b"not wasm").is_err());
        // An export section with `hd.init`, a function.
        let mut e = b"\0asm\x01\0\0\0".to_vec();
        e.extend([7, 11, 1, 7]);
        e.extend(b"hd.init");
        e.extend([0, 0]);
        assert_eq!(module_exports(&e).expect("exports"), ["hd.init"]);
        // Those that are asked for.
        let ids = |wasm, named| {
            let sections = sections_of(wasm, &[2, 7], named).expect("sections");
            sections.iter().map(|s| s.0).collect::<Vec<_>>()
        };
        assert_eq!(ids(&m, &[]), [2]);
        assert_eq!(ids(&m, &["y", "x"]), [0, 2]);
        assert_eq!(ids(&e, &["x"]), [7]);
        assert!(sections_of(b"not wasm", &[], &[]).is_err());
    }
    /// A module without its code still says where each body was, and so does
    /// a projection of it.
    #[test]
    fn a_projection_keeps_where_the_bodies_start() {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        m.extend([0, 3, 1, b'x', 9]);
        // Two bodies of 200 bytes and one, at 18 and 219.
        let mut code = vec![2, 0xc8, 1];
        code.extend([0; 200]);
        code.extend([1, 0]);
        m.extend([10, 0xcd, 1]);
        m.extend(&code);
        let sections = line_sections(&m, &["x"]).expect("sections");
        let starts = [&[14][..], b"hd.code.starts", &[2, 19, 0xc9, 1]].concat();
        assert_eq!(sections, [(0, vec![1, b'x', 9].into()), (0, starts.into())]);
        let projected = metadata_projection(&m).expect("metadata");
        assert!(projected.len() < 40);
        assert_eq!(line_sections(&projected, &["x"]), Ok(sections));
        assert_eq!(metadata_projection(&projected), Ok(projected));
        assert!(line_sections(b"nope", &[]).is_err());
    }

    #[test]
    fn cuts_one_custom_section() {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        m.extend([0, 3, 1, b'x', 9, 0, 2, 1, b'y']);
        cut_section(&mut m, "z");
        assert_eq!(m.len(), 17);
        cut_section(&mut m, "x");
        assert_eq!(m, b"\0asm\x01\0\0\0\0\x02\x01y");
    }

    #[test]
    fn validates_startup_metadata_and_detects_sections() {
        use super::{StartupSummary, validate_startup_metadata};
        let custom = |name: &str| {
            let mut s = vec![0u8, u8::try_from(1 + name.len()).expect("len")];
            s.push(u8::try_from(name.len()).expect("len"));
            s.extend(name.bytes());
            s
        };
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        // Import: hd:Console.write_sync (func 0).
        let mut imp = vec![1, 10];
        imp.extend(b"hd:Console");
        imp.push(10);
        imp.extend(b"write_sync");
        imp.extend([0, 0]);
        m.push(2);
        m.push(u8::try_from(imp.len()).expect("len"));
        m.extend(imp);
        // Exports: hd.init and hd.poll.
        let mut exp = vec![2, 7];
        exp.extend(b"hd.init");
        exp.extend([0, 0, 7]);
        exp.extend(b"hd.poll");
        exp.extend([0, 1]);
        m.push(7);
        m.push(u8::try_from(exp.len()).expect("len"));
        m.extend(exp);
        assert_eq!(
            validate_startup_metadata(&m),
            Ok(StartupSummary {
                has_init: true,
                has_poll: true,
                has_capabilities: false,
                has_c_tables: false,
                has_cycles: false,
            })
        );
        m.extend(custom("hd.capabilities"));
        m.extend(custom("hd.c"));
        m.extend(custom("hd.cycles"));
        assert_eq!(
            validate_startup_metadata(&m),
            Ok(StartupSummary {
                has_init: true,
                has_poll: true,
                has_capabilities: true,
                has_c_tables: true,
                has_cycles: true,
            })
        );
        assert!(validate_startup_metadata(b"not wasm").is_err());
        assert!(validate_startup_metadata(&m[..m.len() - 1]).is_err());
    }
}
