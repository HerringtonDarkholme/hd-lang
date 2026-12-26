//! The forms the front half's entries are stored in.

use super::{BuildProfile, Hash128, InitRun, Item, Names, Reader, Writer};

/// A file's code lines (`FileSkim::code_lines`) and length. A `check`
/// entry stores a byte offset as `(code line, offset from its start)`,
/// which an edit of comments and blank lines keeps, since its key holds
/// the lines' contents; an offset before the first code line stays raw.
pub(crate) struct Lines<'a> {
    pub(crate) starts: &'a [u32],
    pub(crate) len: u32,
}

impl Lines<'_> {
    /// The offset in this file; one past its code line's content stays
    /// before the next code line.
    pub(crate) fn read(&self, r: &mut Reader<'_>) -> u32 {
        let (line, off) = (r.u32() as usize, r.u32());
        let first = self.starts.first().copied().unwrap_or(self.len);
        let Some(&start) = self.starts.get(line) else {
            return off.min(first);
        };
        let next = self.starts.get(line + 1).copied().unwrap_or(self.len);
        start.saturating_add(off).min(next)
    }
}

/// Reads a module's test registrations, the section 4 of its `check` entry.
pub(crate) fn decode_regs(
    r: &mut Reader<'_>,
    lines: &Lines<'_>,
) -> Vec<crate::check::tests::TestReg> {
    let opt = |r: &mut Reader<'_>| (r.u8() == 1).then(|| r.str().to_owned());
    let n = r.count();
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(crate::check::tests::TestReg {
            name: r.str().to_owned(),
            kind: r.str().to_owned(),
            body: opt(r),
            ignore: opt(r),
            expect_panic: opt(r),
            unsupported: opt(r),
            at: lines.read(r),
        });
    }
    out
}

/// Reads the runs of an `order` job (`selfhost/src/check/together.hd`): one list
/// per module cycle of the unit.
pub(crate) fn decode_runs(b: &[u8]) -> Option<Vec<Vec<InitRun>>> {
    let mut r = Reader::new(b);
    let cycles = (0..r.count())
        .map(|_| {
            (0..r.count())
                .map(|_| InitRun {
                    module: r.str().to_owned(),
                    start: r.u32(),
                    end: r.u32(),
                    insts: r.u32()..r.u32(),
                })
                .collect()
        })
        .collect();
    r.ok().then_some(cycles)
}

/// Sections are kept joined (length-prefixed) as one `Arc`, so a slot
/// holds one allocation per module.
pub(crate) fn join_sections(sections: &[impl AsRef<[u8]>]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(sections);
    for s in sections {
        w.blob(s.as_ref());
    }
    w.bytes
}

/// Each TIR body of a `check` entry: its item's path hash, and where its
/// wire bytes are in the entry. Decodes no body; `None` when the entry is
/// malformed.
pub(crate) fn body_index(entry: &[u8]) -> Option<Vec<(Hash128, std::ops::Range<usize>)>> {
    let mut r = Reader::new(entry);
    let mut section = None;
    for i in 0..r.count() {
        let b = r.blob();
        if i == 3 {
            section = Some((r.pos() - b.len(), b));
            break;
        }
    }
    let (start, section) = section?;
    let mut r = Reader::new(section);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let item = r.hash();
        let bytes = r.blob();
        let end = start + r.pos();
        out.push((item, end - bytes.len()..end));
    }
    r.ok().then_some(out)
}

/// The profile-specific key of one checked configured body. Check entries
/// keep both keys; `Collect` aliases only the active one to `canonical`.
pub(crate) fn cfg_body_key(canonical: Hash128, profile: BuildProfile) -> Hash128 {
    let mut key = hd_base::StableHasher::new("cfg-body-v1");
    key.hash(canonical);
    key.str(profile.name());
    key.finish()
}

/// The canonical body keys owned by a configured callable: its function
/// body, parameter defaults, and function-facts body.
pub(crate) fn configured_body_keys(names: &Names<'_>, item: &Item) -> Vec<Hash128> {
    if !item.configured() {
        return Vec::new();
    }
    let mut defs = vec![item.def];
    if let Some(sig) = item.sig() {
        for ((name, _), has_default) in sig.params.iter().zip(&sig.defaults) {
            if *has_default {
                defs.push(crate::check::init::default_body_def(
                    names,
                    item.def,
                    names.text(*name),
                ));
            }
        }
    }
    if item.fn_attrs().is_some_and(|a| a.has_facts) {
        defs.push(names.member(item.def, hd_intern::PathKind::Hidden, "facts"));
    }
    defs.into_iter().map(|def| names.path_hash(def)).collect()
}

/// Where a check entry's items section lies in the entry.
pub(crate) fn item_section(entry: &[u8]) -> Option<std::ops::Range<usize>> {
    let bytes = *split_sections(entry)?.get(2)?;
    let start = bytes.as_ptr() as usize - entry.as_ptr() as usize;
    Some(start..start + bytes.len())
}

pub(crate) fn split_sections(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut r = Reader::new(bytes);
    let n = r.count();
    let v: Vec<&[u8]> = (0..n).map(|_| r.blob()).collect();
    r.ok().then_some(v)
}
