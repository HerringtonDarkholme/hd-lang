//! What a program for hd's own engine says beside its code: the names of its exports
//! and its custom sections, in the frame of a Wasm module.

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

    /// An unsigned number.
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

/// Facts discovered in a single zero-allocation validation pass over startup
/// metadata (`validate_startup_metadata`), letting callers skip absent custom
/// section decoders (`hd.capabilities`, `hd.c`) at startup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartupSummary {
    pub has_init: bool,
    pub has_poll: bool,
    pub has_capabilities: bool,
    pub has_c_tables: bool,
}

/// Validates the framing and the export entries in one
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
                        _ => {}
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

/// The section with how many of C's functions come before the imports
/// (`selfhost/src/link/write.hd`).
const C_FUNCTIONS: &str = "hd.c.functions";

/// The section with the program of a module for hd's own engine
/// (`selfhost/src/link/write.hd`), which has no code section.
const PROGRAM: &str = "hd.program";

/// Custom sections that are only needed on a panic trace or profile naming,
/// never during normal module loading or startup. Placed after startup
/// sections in native artifacts so startup reads only the first part.
const COLD_SECTIONS: &[&str] = &[C_FUNCTIONS, "hd.lines", "hd.positions", "hd.names", "name"];

/// The import and export descriptions and custom metadata of `wasm`, split into
/// `(startup, cold)`. `startup` begins with the Wasm header and holds the imports,
/// exports and non-debug custom sections; `cold` holds raw section bytes for
/// panic positions and symbol tables (`hd.lines`, `hd.positions`, `hd.names`,
/// `name`). Concatenating `startup` and `cold`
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
        }
        start = end;
    }
    Ok((startup, cold))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_number_that_ends_early_or_is_too_long_is_an_error() {
        let read = |b: &[u8]| super::Bytes { b, at: 0 }.leb();
        assert_eq!(read(&[0x80]), Err("the module ends early".to_owned()));
        assert_eq!(read(&[0xff; 10]), Err("a number is too long".to_owned()));
        assert_eq!(read(&[&[0xff; 9][..], &[1]].concat()), Ok(u64::MAX));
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
            })
        );
        m.extend(custom("hd.capabilities"));
        m.extend(custom("hd.c"));
        assert_eq!(
            validate_startup_metadata(&m),
            Ok(StartupSummary {
                has_init: true,
                has_poll: true,
                has_capabilities: true,
                has_c_tables: true,
            })
        );
        assert!(validate_startup_metadata(b"not wasm").is_err());
        assert!(validate_startup_metadata(&m[..m.len() - 1]).is_err());
    }
}
