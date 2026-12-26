//! The forms the front half's entries are stored in.

use super::{
    BuildProfile, Code, DefId, EntryKind, Hash128, HashMap, IfaceDiags, IfaceFix, IfaceLabel,
    InitRun, Item, Names, OnceLock, Reader, Run, Severity, UnitIface, Writer, u32_of,
};

/// A file's code lines (`FileSkim::code_lines`) and length. A `check`
/// entry stores a byte offset as `(code line, offset from its start)`,
/// which an edit of comments and blank lines keeps, since its key holds
/// the lines' contents; an offset before the first code line stays raw.
pub(crate) struct Lines<'a> {
    pub(crate) starts: &'a [u32],
    pub(crate) len: u32,
}

impl Lines<'_> {
    #[cfg(feature = "analysis")]
    pub(crate) fn write(&self, w: &mut Writer, at: u32) {
        match self.starts.partition_point(|&s| s <= at) {
            0 => {
                w.u32(u32::MAX);
                w.u32(at);
            }
            k => {
                w.u32(u32_of(k - 1));
                w.u32(at - self.starts[k - 1]);
            }
        }
    }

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

/// The statement count of an encoded init summary; 0 for none.
pub(crate) fn summary_statements(b: &[u8]) -> usize {
    if b.is_empty() {
        return 0;
    }
    Reader::new(b).count()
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

/// The init summaries of one unit's module cycles, by module, and their
/// part key ([`Run::init_inputs`]).
pub(crate) type InitInputs<'a> = (Vec<Vec<(usize, &'a [u8])>>, Hash128);

/// The package's `graph` entry while this run fills it: its key, the
/// units whose init orders are its parts after coherence's, each part's
/// bytes (`None` for one that is blocked or reports a cycle), and how many
/// parts are still running.
pub(crate) struct GraphParts {
    pub(crate) key: Hash128,
    pub(crate) units: Vec<usize>,
    pub(crate) slots: Vec<OnceLock<Option<Vec<u8>>>>,
    pub(crate) left: std::sync::atomic::AtomicUsize,
    /// Whether the entry's miss is claimed, which the last part ends:
    /// with the put, or, when a part has none, without it. A run that
    /// stops before then ends it as it unwinds ([`GraphClaim`]).
    pub(crate) claimed: std::sync::atomic::AtomicBool,
}

/// Ends the graph entry's claim of a run that stops before its last
/// part does (#2021): an internal stop in a part unwinds past it.
pub(crate) struct GraphClaim<'r, 'a>(pub(crate) &'r Run<'a>);

impl Drop for GraphClaim<'_, '_> {
    fn drop(&mut self) {
        if let Some(g) = self.0.graph_parts.get()
            && g.claimed.swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            self.0.host.store.abandon(EntryKind::Graph, &g.key);
        }
    }
}

/// The sections of a package's `graph` entry: an index holding, per
/// part, its section or 0, then each non-empty part. An empty part stores
/// nothing; its key in the entry's key is enough.
pub(crate) fn encode_graph(parts: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut index = Writer::default();
    index.u32(u32_of(parts.len()));
    let mut out = vec![Vec::new()];
    for p in parts {
        if p.is_empty() {
            index.u32(0);
        } else {
            index.u32(u32_of(out.len()));
            out.push(p.clone());
        }
    }
    out[0] = index.bytes;
    out
}

/// Reads what [`encode_graph`] wrote as `n` parts; an empty part is no
/// bytes.
pub(crate) fn decode_graph(sections: &[impl AsRef<[u8]>], n: usize) -> Option<Vec<Vec<u8>>> {
    let mut r = Reader::new(sections.first()?.as_ref());
    if r.u32() as usize != n {
        return None;
    }
    let parts = (0..n)
        .map(|_| match r.u32() as usize {
            0 => Some(Vec::new()),
            i => sections.get(i).map(|section| section.as_ref().to_vec()),
        })
        .collect::<Option<Vec<_>>>()?;
    r.ok().then_some(parts)
}

/// `InitOrder`'s runs for one unit: one list per module cycle.
pub(crate) fn encode_runs(cycles: &[Vec<InitRun>]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(cycles);
    for runs in cycles {
        w.len_of(runs);
        for r in runs {
            w.str(&r.module);
            w.u32(r.start);
            w.u32(r.end);
            w.u32(r.insts.start);
            w.u32(r.insts.end);
        }
    }
    w.bytes
}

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

/// The overlaps of a coherence run, each reported impl as its unit's
/// index and its item's index in that unit's interface.
pub(crate) fn encode_overlaps(
    found: &[(DefId, DefId, String)],
    all: &[&UnitIface],
) -> Option<Vec<u8>> {
    // One index for both endpoints of every overlap, O(items + findings),
    // rather than scanning every interface for each endpoint.
    let locations: HashMap<_, _> = all
        .iter()
        .enumerate()
        .flat_map(|(f, iface)| {
            iface
                .items
                .iter()
                .enumerate()
                .map(move |(i, item)| (item.def, (f, i)))
        })
        .collect();
    let mut w = Writer::default();
    w.len_of(found);
    for (item, other, msg) in found {
        for def in [item, other] {
            // An absent endpoint leaves the graph uncached; the caller still
            // reports every finding from this run.
            let &(f, i) = locations.get(def)?;
            w.u32(u32_of(f));
            w.u32(u32_of(i));
        }
        w.str(msg);
    }
    Some(w.bytes)
}

pub(crate) fn decode_overlaps(b: &[u8], all: &[&UnitIface]) -> Option<Vec<(DefId, DefId, String)>> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let f = r.u32() as usize;
        let i = r.u32() as usize;
        let item = all.get(f)?.items.get(i)?.def;
        let f = r.u32() as usize;
        let i = r.u32() as usize;
        let other = all.get(f)?.items.get(i)?.def;
        out.push((item, other, r.str().to_owned()));
    }
    (r.ok() && r.at_end()).then_some(out)
}

pub(crate) fn decode_anchor(r: &mut Reader<'_>) -> hd_iface::anchor::Anchor {
    hd_iface::anchor::Anchor {
        decl: r.u32(),
        member: r.u32(),
        tok: r.u32(),
        count: r.u32(),
    }
}

pub(crate) fn read_labels(r: &mut Reader<'_>) -> Vec<IfaceLabel> {
    (0..r.count())
        .map(|_| IfaceLabel {
            module: r.str().to_owned(),
            anchor: decode_anchor(r),
            message: r.str().to_owned(),
        })
        .collect()
}

pub(crate) fn decode_iface_diags(b: &[u8]) -> Option<IfaceDiags> {
    let mut r = Reader::new(b);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let m = r.u32() as usize;
        let code = Code::from_name(r.str()).unwrap_or(Code::Unsupported);
        let severity = if r.u8() == 0 {
            Severity::Error
        } else {
            Severity::Warning
        };
        let a = decode_anchor(&mut r);
        let msg = r.str().to_owned();
        let mut fixes = Vec::new();
        for _ in 0..r.count() {
            let title = r.str().to_owned();
            let exact = r.u8() == 1;
            let mut edits = Vec::new();
            for _ in 0..r.count() {
                let m = r.u32() as usize;
                let a = decode_anchor(&mut r);
                let (lo, hi) = (r.u32(), r.u32());
                edits.push((m, a, lo, hi, r.str().to_owned()));
            }
            fixes.push(IfaceFix {
                title,
                exact,
                edits,
            });
        }
        let labels = read_labels(&mut r);
        out.push((m, code, severity, a, msg, fixes, labels));
    }
    r.ok().then_some(out)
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
