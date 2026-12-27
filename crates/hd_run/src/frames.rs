//! A panic's frames (`crates/hd_wasm/DESIGN.md` §15.9): the engine's backtrace, as
//! function index and module byte offset per frame, mapped through the
//! module's `hd.lines` rows to an anchor, a TIR instruction in the body of
//! the item the function compiles. The caller resolves anchors to
//! `FILE:LINE` against the current sources (`cli.test.report.frame`).
//!
//! Trap reporting reads the table on demand. Explicitly requested profiling also
//! reads existing metadata to symbolize the resulting samples.
//! Names come from `name`, compact `hd.names`, or resolved `hd.positions`.
//!
//! A module that `hd build` wrote stands alone (`docs/compiler/back-half.md`
//! "Positions"): its `hd.positions` section gives each anchor's file, line
//! and printed function name, resolved when it was written, so `hd
//! FILE.wasm` prints a panic's frames without the compiler's cache.

use hd_base::HashMap;
use hd_base::SliceSort as _;

use crate::imports::{Bytes, all_sections, import_kinds};

/// Original body offsets in metadata projections that omit the code section.
pub(crate) const CODE_STARTS: &str = "hd.code.starts";

/// A frame of an engine's backtrace: function index, module byte offset.
pub type RawFrame = (u32, u32);

/// A resolved frame: file, printed name and line.
pub type Frame = (String, String, u32);

/// A written module's inlined frames of one row: (function index, row),
/// then each frame before the row's own, innermost first.
pub type Inlined = ((u32, u32), Vec<Frame>);

/// A written module's row, (function index, row), of an operation whose
/// integer type is a literal's `usize` default
/// (`flow.panic.report.fallback`), and the name of the local it reads.
pub type Fallback = ((u32, u32), Option<String>);

/// A frame that lands on an anchored call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchored {
    /// The stable path of the item whose body holds the anchor: the
    /// function's name (`path#sub`) without its `#sub` suffix.
    pub item: String,
    /// The anchor: the TIR instruction's index in the item's body.
    pub inst: u32,
}

/// A module's line table, parsed once and shared by every case of a test
/// program (§15.9, Q2).
#[derive(Clone, Debug, Default)]
pub struct LineTable {
    /// The number of imported functions: the index of the first function
    /// with a body.
    imports: u32,
    /// The module offset of each function body, by defined function.
    starts: Vec<u64>,
    names: HashMap<u32, String>,
    /// Per function index, its rows: offset in its body, anchor; sorted.
    rows: HashMap<u32, Vec<(u32, u32)>>,
    /// A written module's resolved rows: per function index, its file and
    /// printed name, and per row of its `hd.lines` (in that order) the
    /// line, 0 for a row the build could not resolve.
    resolved: HashMap<u32, (String, String, Vec<u32>)>,
    /// Per function, the inlined frames an anchor `INLINED | k` names:
    /// entry `k` is the callee's stable path, its instruction and the
    /// anchor of the call, which may be another entry's.
    inlined: HashMap<u32, Vec<(String, u32, u32)>>,
    /// A written module's resolved inlined frames: per function and row,
    /// the frames before the row's own, innermost first, as file, printed
    /// name and line.
    resolved_inlined: HashMap<(u32, u32), Vec<Frame>>,
    /// A written module's rows of [`Fallback`]s.
    fallback: HashMap<(u32, u32), Option<String>>,
}

/// The bit of an `hd.lines` anchor that names an inlined frame
/// (`pkg.tir.body.INLINED`).
const INLINED: u32 = 1 << 31;

/// Property-test frame classes use canonical item paths, shared by both engines.
fn frame_class(item: &str, hidden: bool) -> char {
    if hidden {
        'h'
    } else if matches!(item, "std/testing/prop_case" | "std/testing/prop_with_case") {
        'p'
    } else if item.starts_with("std/") {
        's'
    } else {
        'u'
    }
}

impl LineTable {
    /// Reads the table of a module; a module without `hd.lines` has no rows.
    pub fn parse(wasm: &[u8]) -> Result<LineTable, String> {
        let sections = all_sections(wasm)?;
        let imports = u32::try_from(import_kinds(wasm)?.iter().filter(|i| i.2 == 0).count())
            .map_err(|e| e.to_string())?;
        let mut t = LineTable {
            imports,
            ..LineTable::default()
        };
        for (id, start, body) in sections {
            match id {
                10 => t.starts = crate::imports::code_starts(start, body)?,
                0 => {
                    let mut r = Bytes { b: body, at: 0 };
                    match r.name()?.as_str() {
                        CODE_STARTS => {
                            t.starts.clear();
                            let mut offset = 0u64;
                            for _ in 0..r.len()? {
                                let delta = hd_base::leb::get(r.b, &mut r.at, 64)
                                    .ok_or("invalid code-body offset")?;
                                offset = offset
                                    .checked_add(delta)
                                    .ok_or("code-body offset overflow")?;
                                t.starts.push(offset);
                            }
                        }
                        "name" => t.names_section(&mut r)?,
                        "hd.names" => {
                            for _ in 0..r.len()? {
                                let f = num(&mut r)?;
                                t.names.insert(f, r.name()?);
                            }
                        }
                        "hd.lines" => {
                            for _ in 0..r.len()? {
                                let f = num(&mut r)?;
                                let mut rows = Vec::new();
                                let mut off = 0u32;
                                for _ in 0..r.len()? {
                                    off = off
                                        .checked_add(num(&mut r)?)
                                        .ok_or("a row offset is too large")?;
                                    rows.push((off, num(&mut r)?));
                                }
                                t.rows.insert(f, rows);
                            }
                        }
                        "hd.inlined" => {
                            let mut paths = Vec::new();
                            for _ in 0..r.len()? {
                                paths.push(r.name()?);
                            }
                            for _ in 0..r.len()? {
                                let f = num(&mut r)?;
                                let mut frames = Vec::new();
                                for _ in 0..r.len()? {
                                    let path =
                                        paths.get(num(&mut r)? as usize).ok_or("a path index")?;
                                    frames.push((path.clone(), num(&mut r)?, num(&mut r)?));
                                }
                                t.inlined.insert(f, frames);
                            }
                        }
                        "hd.positions" => {
                            let mut strings = Vec::new();
                            for _ in 0..r.len()? {
                                strings.push(r.name()?);
                            }
                            let string = |i: u32| {
                                strings
                                    .get(i as usize)
                                    .cloned()
                                    .ok_or("a string index out of range")
                            };
                            for _ in 0..r.len()? {
                                let f = num(&mut r)?;
                                let file = string(num(&mut r)?)?;
                                let name = string(num(&mut r)?)?;
                                let mut lines = Vec::new();
                                let mut line = 0i64;
                                for _ in 0..r.len()? {
                                    line += zigzag(num(&mut r)?);
                                    lines.push(u32::try_from(line).map_err(|e| e.to_string())?);
                                }
                                t.resolved.insert(f, (file, name, lines));
                            }
                            for _ in 0..if r.at < r.b.len() { r.len()? } else { 0 } {
                                let key = (num(&mut r)?, num(&mut r)?);
                                let mut frames = Vec::new();
                                for _ in 0..r.len()? {
                                    let (file, name) =
                                        (string(num(&mut r)?)?, string(num(&mut r)?)?);
                                    frames.push((file, name, num(&mut r)?));
                                }
                                t.resolved_inlined.insert(key, frames);
                            }
                            for _ in 0..if r.at < r.b.len() { r.len()? } else { 0 } {
                                let key = (num(&mut r)?, num(&mut r)?);
                                let local = match num(&mut r)? {
                                    0 => None,
                                    i => Some(string(i - 1)?),
                                };
                                t.fallback.insert(key, local);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Ok(t)
    }

    /// A profiler's defined-function index, excluding imported functions.
    /// Written release metadata resolves names through `hd.positions`.
    #[must_use]
    pub fn defined_function_name(&self, defined: u32) -> Option<&str> {
        let index = self.imports.checked_add(defined)?;
        self.resolved
            .get(&index)
            .map(|(_, name, _)| name.as_str())
            .or_else(|| self.names.get(&index).map(String::as_str))
    }

    /// Each function with rows, in index order: its index, the stable
    /// path of its item, and per row in `hd.lines` order the frames it
    /// stands for ([`LineTable::frames`]), which `hd build` resolves into
    /// `hd.positions`.
    #[must_use]
    pub fn functions(&self) -> Vec<(u32, String, Vec<Vec<Anchored>>)> {
        let mut fs: Vec<&u32> = self.rows.keys().collect();
        fs.sort_stable();
        fs.into_iter()
            .filter_map(|f| {
                let name = self.names.get(f)?;
                let item = name
                    .rsplit_once('#')
                    .map_or(name.as_str(), |(item, _)| item);
                let rows = self.rows[f].iter().map(|&(_, a)| self.frames(*f, a, item));
                Some((*f, item.to_owned(), rows.collect()))
            })
            .collect()
    }

    /// The frames a row of function `f` with anchor `a` stands for,
    /// innermost first: an inlined copy's callees, then the function's own
    /// item at the call, as if the calls had not been inlined.
    fn frames(&self, f: u32, mut a: u32, item: &str) -> Vec<Anchored> {
        let mut out = Vec::new();
        while a & INLINED != 0
            && let Some((path, inst, call)) = self
                .inlined
                .get(&f)
                .and_then(|t| t.get((a & !INLINED) as usize))
        {
            out.push(Anchored {
                item: path.clone(),
                inst: *inst,
            });
            a = *call;
        }
        out.push(Anchored {
            item: item.to_owned(),
            inst: a,
        });
        out
    }

    /// The row index of each frame that lands on a row, as `anchor` finds
    /// it: function index and row.
    fn rows_of(&self, frames: &[RawFrame]) -> Vec<(u32, usize)> {
        frames
            .iter()
            .filter_map(|&(f, addr)| {
                let rows = self.rows.get(&f)?;
                let start = *self.starts.get(f.checked_sub(self.imports)? as usize)?;
                let at = u64::from(addr).checked_sub(start)?;
                let k = rows
                    .partition_point(|&(off, _)| u64::from(off) <= at)
                    .checked_sub(1)?;
                Some((f, k))
            })
            .collect()
    }

    /// A written module's frames as `FILE:LINE FUNCTION` lines, panic site
    /// first, from its `hd.positions` section; empty when it has none.
    #[must_use]
    pub fn resolved_lines(&self, frames: &[RawFrame]) -> Vec<String> {
        self.rows_of(frames)
            .into_iter()
            .flat_map(|(f, k)| {
                let row = u32::try_from(k).unwrap_or(u32::MAX);
                let own = self.resolved.get(&f).and_then(|(file, name, lines)| {
                    Some((file.clone(), name.clone(), *lines.get(k)?))
                });
                let inlined = self.resolved_inlined.get(&(f, row)).cloned();
                inlined
                    .into_iter()
                    .flatten()
                    .chain(own)
                    .filter(|x| x.2 != 0)
            })
            .map(|(file, name, line)| format!("{file}:{line} {name}"))
            .collect()
    }

    /// What a written module's `hd.positions` says of the operation that
    /// panicked, if it is a [`Fallback`]: the name of the local it reads.
    #[must_use]
    pub fn fallback(&self, frames: &[RawFrame]) -> Option<Option<&str>> {
        let &(f, k) = self.rows_of(frames).first()?;
        let local = self.fallback.get(&(f, u32::try_from(k).ok()?))?;
        Some(local.as_deref())
    }

    /// The function names of a `name` section (subsection 1).
    fn names_section(&mut self, r: &mut Bytes<'_>) -> Result<(), String> {
        while r.at < r.b.len() {
            let id = r.byte()?;
            let size = r.len()?;
            let end = r.at.checked_add(size).ok_or("a subsection is too long")?;
            if id == 1 {
                for _ in 0..r.len()? {
                    let f = num(r)?;
                    self.names.insert(f, r.name()?);
                }
            }
            r.at = end;
        }
        Ok(())
    }

    /// One class per function index, for a property failure's origin
    /// (`std-testing.prop.origin`): `h` for a function whose frames a
    /// panic's frame list leaves out (one without rows, such as a runtime
    /// helper or a panic stub, or one whose item `hidden` names), `p` for
    /// the std body of a property case, `s` for any other std function,
    /// and `u` for any other.
    #[must_use]
    pub fn classes(&self, hidden: impl Fn(&str) -> bool) -> String {
        let count = u32::try_from(self.starts.len()).unwrap_or(u32::MAX) + self.imports;
        (0..count)
            .map(|f| {
                let Some(name) = self.names.get(&f).filter(|_| self.rows.contains_key(&f)) else {
                    return 'h';
                };
                let item = name
                    .rsplit_once('#')
                    .map_or(name.as_str(), |(item, _)| item);
                frame_class(item, hidden(item))
            })
            .collect()
    }

    /// The frames that land on an anchored call, innermost first. A frame
    /// belongs to the row with the greatest offset at or below its address
    /// (§15.9, Q1). A frame in a function without rows, such as a runtime
    /// helper or a panic stub, is not reported, so an explicit panic's
    /// first frame is the call of its stub.
    #[must_use]
    pub fn anchor(&self, frames: &[RawFrame]) -> Vec<Anchored> {
        frames
            .iter()
            .filter_map(|&(f, addr)| {
                let rows = self.rows.get(&f)?;
                let start = *self.starts.get(f.checked_sub(self.imports)? as usize)?;
                let at = u64::from(addr).checked_sub(start)?;
                let k = rows
                    .partition_point(|&(off, _)| u64::from(off) <= at)
                    .checked_sub(1)?;
                let name = self.names.get(&f)?;
                let item = name
                    .rsplit_once('#')
                    .map_or(name.as_str(), |(item, _)| item);
                Some(self.frames(f, rows[k].1, item))
            })
            .flatten()
            .collect()
    }
}

fn cut_custom(wasm: &mut Vec<u8>, target: &str) {
    let Ok(sections) = all_sections(wasm) else {
        return;
    };
    let mut start = 8;
    for (id, at, body) in sections {
        let end = at + body.len();
        if id == 0 && (Bytes { b: body, at: 0 }).name().is_ok_and(|n| n == target) {
            wasm.drain(start..end);
            return;
        }
        start = end;
    }
}

/// A module without its `hd.inlined` section, which `hd build` drops once
/// `hd.positions` holds the frames it names.
pub fn cut_inlined(wasm: &mut Vec<u8>) {
    cut_custom(wasm, "hd.inlined");
}

/// A module without its `hd.names` section, which `hd build` drops once
/// `hd.positions` holds every function name needed by a written module.
pub fn cut_names(wasm: &mut Vec<u8>) {
    cut_custom(wasm, "hd.names");
}

fn num(r: &mut Bytes<'_>) -> Result<u32, String> {
    u32::try_from(r.leb()?).map_err(|e| e.to_string())
}

/// A zigzag-encoded delta: 0, -1, 1, -2, … as 0, 1, 2, 3, ….
fn zigzag(v: u32) -> i64 {
    let v = i64::from(v);
    if v & 1 == 0 { v >> 1 } else { -((v + 1) >> 1) }
}

/// The `hd.positions` custom section, ready to append to a module: a
/// table of the file paths and printed names, each once; then per function
/// (its index, file and name as table indices), the line of each of its
/// `hd.lines` rows in order, as zigzag deltas from the row before (0 is a
/// row the build could not resolve). Each entry is (function index, file,
/// printed name, lines). Then, when a row stands for inlined frames, per
/// such row (function index, row) the frames before its own, innermost
/// first, as file, name and line (each a [`Inlined`] entry). Then, when
/// there is one, the [`Fallback`] rows: function index, row, and the local's
/// name as a table index plus 1, or 0.
#[must_use]
pub fn positions_section(
    funcs: &[(u32, String, String, Vec<u32>)],
    inlined: &[Inlined],
    fallback: &[Fallback],
) -> Vec<u8> {
    fn leb(out: &mut Vec<u8>, v: usize) {
        hd_base::leb::put(out, v as u64);
    }
    fn name(out: &mut Vec<u8>, s: &str) {
        leb(out, s.len());
        out.extend_from_slice(s.as_bytes());
    }
    // Each path and name gets its table index on first sight: one hash
    // lookup per use, so the section costs time linear in the functions
    // and frames, not in functions times distinct names.
    fn index<'s>(
        s: &'s str,
        strings: &mut Vec<&'s str>,
        seen: &mut HashMap<&'s str, usize>,
    ) -> usize {
        *seen.entry(s).or_insert_with(|| {
            strings.push(s);
            strings.len() - 1
        })
    }
    let mut strings: Vec<&str> = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::default();
    let mut rows = Vec::new();
    for (f, file, fname, lines) in funcs {
        let (fi, ni) = (
            index(file, &mut strings, &mut seen),
            index(fname, &mut strings, &mut seen),
        );
        rows.push((*f, fi, ni, lines));
    }
    let mut frames = Vec::new();
    for ((f, k), list) in inlined {
        let list: Vec<_> = list
            .iter()
            .map(|(file, name, line)| {
                let file = index(file, &mut strings, &mut seen);
                (file, index(name, &mut strings, &mut seen), *line)
            })
            .collect();
        frames.push((*f, *k, list));
    }
    let fallback: Vec<_> = fallback
        .iter()
        .map(|((f, k), local)| {
            let local = local.as_deref();
            let local = local.map_or(0, |l| index(l, &mut strings, &mut seen) + 1);
            (*f, *k, local)
        })
        .collect();
    let mut body = Vec::new();
    name(&mut body, "hd.positions");
    leb(&mut body, strings.len());
    for s in &strings {
        name(&mut body, s);
    }
    leb(&mut body, rows.len());
    for (f, fi, ni, lines) in rows {
        leb(&mut body, f as usize);
        leb(&mut body, fi);
        leb(&mut body, ni);
        leb(&mut body, lines.len());
        let mut last = 0i64;
        for &line in lines {
            let d = i64::from(line) - last;
            last = i64::from(line);
            let z = if d >= 0 { d << 1 } else { ((-d) << 1) - 1 };
            leb(&mut body, usize::try_from(z).unwrap_or(0));
        }
    }
    if !frames.is_empty() || !fallback.is_empty() {
        leb(&mut body, frames.len());
    }
    for (f, k, list) in frames {
        leb(&mut body, f as usize);
        leb(&mut body, k as usize);
        leb(&mut body, list.len());
        for (fi, ni, line) in list {
            leb(&mut body, fi);
            leb(&mut body, ni);
            leb(&mut body, line as usize);
        }
    }
    if !fallback.is_empty() {
        leb(&mut body, fallback.len());
    }
    for (f, k, local) in fallback {
        leb(&mut body, f as usize);
        leb(&mut body, k as usize);
        leb(&mut body, local);
    }
    let mut out = vec![0];
    leb(&mut out, body.len());
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::{Anchored, LineTable};

    fn leb(out: &mut Vec<u8>, v: u32) {
        hd_base::leb::put(out, v.into());
    }

    fn section(m: &mut Vec<u8>, id: u8, body: &[u8]) {
        m.push(id);
        leb(m, u32::try_from(body.len()).expect("len"));
        m.extend(body);
    }

    fn custom(m: &mut Vec<u8>, name: &str, data: &[u8]) {
        let mut body = Vec::new();
        leb(&mut body, u32::try_from(name.len()).expect("len"));
        body.extend(name.bytes());
        body.extend(data);
        section(m, 0, &body);
    }

    /// One imported function (index 0) and two bodies (1 and 2) of ten
    /// bytes each; function 2 has rows at offsets 3 and 7.
    fn module(names: &str) -> Vec<u8> {
        module_lines(names, &[1, 2, 2, 3, 5, 4, 9])
    }

    fn module_lines(names: &str, lines: &[u8]) -> Vec<u8> {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        section(&mut m, 2, &[1, 1, b'm', 1, b'f', 0, 0]);
        let mut code = vec![2];
        for _ in 0..2 {
            code.push(10);
            code.extend([0; 10]);
        }
        section(&mut m, 10, &code);
        custom(&mut m, "hd.lines", lines);
        let mut entries = vec![2, 1, 1, b'g', 2];
        entries.push(u8::try_from("app/main/f#0".len()).expect("len"));
        entries.extend(b"app/main/f#0");
        if names == "name" {
            let mut sub = vec![1];
            leb(&mut sub, u32::try_from(entries.len()).expect("len"));
            sub.extend(&entries);
            custom(&mut m, "name", &sub);
        } else {
            custom(&mut m, "hd.names", &entries);
        }
        m
    }

    #[test]
    fn profiling_names_account_for_imports_without_changing_the_module()
    -> Result<(), Box<dyn std::error::Error>> {
        let wasm = module("hd.names");
        let table = LineTable::parse(&wasm)?;
        assert_eq!(table.defined_function_name(0), Some("g"));
        assert_eq!(table.defined_function_name(1), Some("app/main/f#0"));
        assert_eq!(table.defined_function_name(2), None);
        assert_eq!(table.defined_function_name(u32::MAX), None);
        Ok(())
    }

    #[test]
    fn property_frame_classes_read_stable_item_paths() -> Result<(), Box<dyn std::error::Error>> {
        for names in ["name", "hd.names"] {
            for (path, class) in [
                ("std/testing/assert#0", "s"),
                ("std/testing/prop_case#0", "p"),
                ("std/testing/prop_with_case#0", "p"),
                ("std/testing/assert_equal#0", "h"),
                ("app/main/assert#0", "u"),
                ("stdish/testing/assert#0", "u"),
            ] {
                let mut wasm = module(names);
                super::cut_names(&mut wasm);
                let mut entries = vec![1, 2];
                leb(&mut entries, u32::try_from(path.len())?);
                entries.extend(path.bytes());
                if names == "name" {
                    let mut subsection = vec![1];
                    leb(&mut subsection, u32::try_from(entries.len())?);
                    subsection.extend(entries);
                    custom(&mut wasm, names, &subsection);
                } else {
                    custom(&mut wasm, names, &entries);
                }
                let table = LineTable::parse(&wasm)?;
                assert_eq!(
                    table.classes(|item| item == "std/testing/assert_equal"),
                    format!("hh{class}"),
                    "{names}: {path}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn profiling_names_use_written_positions_without_standard_names()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut wasm = module("hd.names");
        super::cut_names(&mut wasm);
        wasm.extend(super::positions_section(
            &[(2, "main.hd".into(), "hot_vm_loop".into(), vec![1, 2])],
            &[],
            &[],
        ));
        let metadata = crate::metadata_projection(&wasm)?;
        let table = LineTable::parse(&metadata)?;
        assert_eq!(table.defined_function_name(1), Some("hot_vm_loop"));
        assert_eq!(table.defined_function_name(0), None);
        Ok(())
    }

    #[test]
    fn metadata_projection_keeps_original_function_offsets() {
        let wasm = module("hd.names");
        let original = LineTable::parse(&wasm).expect("original table");
        let metadata = crate::metadata_projection(&wasm).expect("metadata");
        let projected = LineTable::parse(&metadata).expect("projected table");
        assert_eq!(projected.starts, original.starts);
        assert!(
            crate::imports::all_sections(&metadata)
                .expect("sections")
                .iter()
                .all(|&(id, _, _)| id != 10 && id != 11)
        );
        for (index, &start) in original.starts.iter().enumerate() {
            for offset in 0..10 {
                let frame = [(
                    original.imports + u32::try_from(index).expect("index"),
                    u32::try_from(start).expect("fixture offset") + offset,
                )];
                assert_eq!(projected.anchor(&frame), original.anchor(&frame));
            }
        }
    }

    #[test]
    fn frames_map_to_the_greatest_row_at_or_below_them() {
        for names in ["name", "hd.names"] {
            let m = module(names);
            let t = LineTable::parse(&m).expect("parses");
            // Function 2's body starts after function 1's ten bytes.
            let start = u32::try_from(t.starts[1]).expect("small fixture");
            let at = |inst| Anchored {
                item: "app/main/f".into(),
                inst,
            };
            assert_eq!(
                t.anchor(&[
                    (0, 0),
                    (1, u32::try_from(t.starts[0]).expect("small fixture") + 4),
                    (2, start + 2),
                    (2, start + 3),
                    (2, start + 6),
                    (2, start + 9),
                ]),
                [at(5), at(5), at(9)]
            );
        }
    }

    /// A written module's `hd.positions` gives each row's file, line and
    /// function, and `functions` lists what `hd build` resolves.
    #[test]
    fn a_written_module_prints_its_resolved_frames() {
        let mut m = module("name");
        let t = LineTable::parse(&m).expect("parses");
        let f = |inst| Anchored {
            item: "app/main/f".into(),
            inst,
        };
        assert_eq!(
            t.functions(),
            [(2, "app/main/f".to_owned(), vec![vec![f(5)], vec![f(9)]])]
        );
        let start = u32::try_from(t.starts[1]).expect("small fixture");
        assert!(t.resolved_lines(&[(2, start + 3)]).is_empty());
        m.extend(super::positions_section(
            &[(2, "src/main.hd".into(), "app.main.f".into(), vec![4, 7])],
            &[],
            &[((2, 0), Some("i".into())), ((2, 1), None)],
        ));
        let t = LineTable::parse(&m).expect("parses with positions");
        assert_eq!(
            t.resolved_lines(&[(2, start + 8), (2, start + 3)]),
            ["src/main.hd:7 app.main.f", "src/main.hd:4 app.main.f"]
        );
        assert_eq!(t.fallback(&[(2, start + 3)]), Some(Some("i")));
        assert_eq!(t.fallback(&[(2, start + 8), (2, start + 3)]), Some(None));
    }

    /// A row in an inlined copy stands for the callee's frame, then the
    /// call's, both in the line table and in a written module.
    #[test]
    fn an_inlined_row_reports_the_callee_then_the_call() {
        let mut lines = vec![1, 2, 2, 3, 5, 4];
        leb(&mut lines, 1 << 31);
        let mut m = module_lines("name", &lines);
        let mut frames = vec![1, 7];
        frames.extend(b"std/t/g");
        frames.extend([1, 2, 1, 0, 6, 5]);
        custom(&mut m, "hd.inlined", &frames);
        let t = LineTable::parse(&m).expect("parses");
        let (f, g) = (
            |inst| Anchored {
                item: "app/main/f".into(),
                inst,
            },
            Anchored {
                item: "std/t/g".into(),
                inst: 6,
            },
        );
        let start = u32::try_from(t.starts[1]).expect("small fixture");
        assert_eq!(t.anchor(&[(2, start + 8)]), [g.clone(), f(5)]);
        assert_eq!(
            t.functions(),
            [(2, "app/main/f".to_owned(), vec![vec![f(5)], vec![g, f(5)]])]
        );
        let frames = vec![("<std>/t.hd".to_owned(), "std.t.g".to_owned(), 12)];
        let n = m.len();
        super::cut_inlined(&mut m);
        assert_eq!(m.len(), n - 28);
        m.extend(super::positions_section(
            &[(2, "src/main.hd".into(), "app.main.f".into(), vec![4, 4])],
            &[((2, 1), frames)],
            &[],
        ));
        let t = LineTable::parse(&m).expect("parses with positions");
        assert_eq!(
            t.resolved_lines(&[(2, start + 8)]),
            ["<std>/t.hd:12 std.t.g", "src/main.hd:4 app.main.f"]
        );
        assert_eq!(t.fallback(&[(2, start + 8)]), None);
    }

    /// Each path and name is in the string table once, in first-seen
    /// order, however many functions share it.
    #[test]
    fn positions_name_each_string_once_in_first_seen_order() {
        let funcs: Vec<_> = (0..300)
            .map(|f| (f, format!("src/m{}.hd", f % 3), "app.f".to_owned(), vec![1]))
            .collect();
        let section = super::positions_section(&funcs, &[], &[]);
        // id 0, the size (two LEB bytes here), the name, then the table.
        let body = &section[3..];
        let tag = b"hd.positions";
        assert_eq!(&body[1..=tag.len()], tag);
        let mut at = 1 + tag.len();
        let mut strings = Vec::new();
        for _ in 0..body[at] {
            at += 1;
            let len = usize::from(body[at]);
            strings.push(std::str::from_utf8(&body[at + 1..=at + len]).expect("utf-8"));
            at += len;
        }
        assert_eq!(strings, ["src/m0.hd", "app.f", "src/m1.hd", "src/m2.hd"]);
    }

    #[test]
    fn a_module_without_a_table_maps_no_frame() {
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        section(&mut m, 10, &[1, 2, 0, 0x0b]);
        let t = LineTable::parse(&m).expect("parses");
        assert!(t.anchor(&[(0, 9)]).is_empty());
        assert!(LineTable::parse(b"nope").is_err());
    }
}
