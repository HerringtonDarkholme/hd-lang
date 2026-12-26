//! The forms the front half's entries are stored in.

use super::{
    Arc, BuildProfile, Code, DefId, EntryKind, Hash128, HashMap, IfaceDiags, IfaceFix, IfaceLabel,
    InitRun, InputBinding, Item, Names, OnceLock, Reader, Run, Severity, Span, Src, StageResult,
    UnitIface, Writer, u32_of,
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
    pub(crate) const RAW: u32 = u32::MAX;

    pub(crate) fn write(&self, w: &mut Writer, at: u32) {
        match self.starts.partition_point(|&s| s <= at) {
            0 => {
                w.u32(Self::RAW);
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

/// The bindings of an encoded flow ([`joint::encode_flow`]) that only their
/// statement stores; empty for none.
pub(crate) fn summary_constants(b: &[u8], names: &Names<'_>) -> Option<Vec<DefId>> {
    if b.is_empty() {
        return Some(Vec::new());
    }
    let mut r = Reader::new(b);
    // Its statements and its crossing closures.
    let _ = (r.count(), r.count());
    let t = hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    (0..r.count()).map(|_| t.def(r.u32())).collect()
}

/// The statement count of an encoded init summary; 0 for none.
pub(crate) fn summary_statements(b: &[u8]) -> usize {
    if b.is_empty() {
        return 0;
    }
    Reader::new(b).count()
}

/// A REPL input's top-level bindings in its `check` entry (its input
/// interface): the type tables, then each binding's item, type and flags
/// (bit 0 `:=`, bit 1 `let mut`), in statement order.
pub(crate) fn encode_bindings(
    bindings: &[InputBinding],
    names: &Names<'_>,
) -> StageResult<Vec<u8>> {
    let mut t = hd_types::wire::TableWriter::new(names.pool, names.paths, names.syms);
    let mut body = Writer::default();
    body.len_of(bindings);
    for b in bindings {
        body.u32(t.def(b.def));
        body.u32(t.ty(b.ty)?);
        body.u8(u8::from(b.short) | (u8::from(b.mutable) << 1));
    }
    let mut w = Writer::default();
    t.write(&mut w);
    w.bytes.extend_from_slice(&body.bytes);
    Ok(w.bytes)
}

pub(crate) fn decode_bindings(b: &[u8], names: &Names<'_>) -> Option<Vec<InputBinding>> {
    let mut r = Reader::new(b);
    let t = hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let def = t.def(r.u32())?;
        let ty = t.ty(r.u32())?;
        let flags = r.u8();
        out.push(InputBinding {
            def,
            ty,
            short: flags & 1 != 0,
            mutable: flags & 2 != 0,
        });
    }
    r.ok().then_some(out)
}

/// A module's test registrations, as its test-role `check` entry holds them.
pub(crate) fn encode_regs(
    regs: &[crate::check::tests::TestReg],
    w: &mut Writer,
    lines: &Lines<'_>,
) {
    let opt = |w: &mut Writer, s: &Option<String>| match s {
        Some(s) => {
            w.u8(1);
            w.str(s);
        }
        None => w.u8(0),
    };
    w.len_of(regs);
    for r in regs {
        w.str(&r.name);
        w.str(&r.kind);
        opt(w, &r.body);
        opt(w, &r.ignore);
        opt(w, &r.expect_panic);
        opt(w, &r.unsupported);
        lines.write(w, r.at);
    }
}

/// The registrations as a test run's link reads them: everything but
/// their positions, which the runner reads from the `check` entry.
pub(crate) fn regs_hash(regs: &[crate::check::tests::TestReg]) -> Hash128 {
    let mut h = hd_base::StableHasher::new("test-regs");
    let opt = |h: &mut hd_base::StableHasher, s: &Option<String>| match s {
        Some(s) => {
            h.u8(1);
            h.str(s);
        }
        None => h.u8(0),
    };
    h.u32(u32_of(regs.len()));
    for r in regs {
        h.str(&r.name);
        h.str(&r.kind);
        opt(&mut h, &r.body);
        opt(&mut h, &r.ignore);
        opt(&mut h, &r.expect_panic);
        opt(&mut h, &r.unsupported);
    }
    h.finish()
}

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

/// [`UnitIface::names_hash`] over the encoded private-name and loop-name
/// sections of an interface entry.
pub(crate) fn names_hash(private: &[u8], looped: &[u8]) -> Hash128 {
    let mut k = hd_base::StableHasher::new("iface-names");
    k.bytes(private);
    k.bytes(looped);
    k.finish()
}

pub(crate) fn decode_reads(b: &[u8]) -> Option<Vec<(String, bool)>> {
    let mut r = Reader::new(b);
    let reads = (0..r.count())
        .map(|_| (r.str().to_owned(), r.u8() != 0))
        .collect();
    (r.ok() && r.at_end()).then_some(reads)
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
    all: &[Arc<UnitIface>],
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

pub(crate) fn decode_overlaps(
    b: &[u8],
    all: &[Arc<UnitIface>],
) -> Option<Vec<(DefId, DefId, String)>> {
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

pub(crate) fn decode_transitive(b: &[u8]) -> Option<(Hash128, Vec<String>)> {
    let mut r = Reader::new(b);
    let visible = r.hash();
    let paths = (0..r.count()).map(|_| r.str().to_owned()).collect();
    (r.ok() && r.at_end()).then_some((visible, paths))
}

/// Where a fix-it edit of `span` sits, without byte offsets: an anchor of
/// the token at its start, and its start and end as byte distances from
/// that token's start ([`IfaceFix`]). An empty edit is anchored by the
/// byte after it.
pub(crate) fn edit_anchor(
    index: &hd_iface::anchor::SpanIndex,
    src: &Src<'_>,
    span: Span,
) -> (hd_iface::anchor::Anchor, u32, u32) {
    let anchor = index.of_span(src, span.lo, span.hi.max(span.lo.saturating_add(1)));
    let base = index.resolve(src, &anchor).map_or(span.lo, |s| s.lo);
    (
        anchor,
        span.lo.wrapping_sub(base),
        span.hi.wrapping_sub(base),
    )
}

pub(crate) fn encode_anchor(w: &mut Writer, a: &hd_iface::anchor::Anchor) {
    for v in [a.decl, a.member, a.tok, a.count] {
        w.u32(v);
    }
}

pub(crate) fn decode_anchor(r: &mut Reader<'_>) -> hd_iface::anchor::Anchor {
    hd_iface::anchor::Anchor {
        decl: r.u32(),
        member: r.u32(),
        tok: r.u32(),
        count: r.u32(),
    }
}

pub(crate) fn write_labels(w: &mut Writer, labels: &[IfaceLabel]) {
    w.len_of(labels);
    for label in labels {
        w.str(&label.module);
        encode_anchor(w, &label.anchor);
        w.str(&label.message);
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

pub(crate) fn encode_iface_diags(d: &IfaceDiags) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(d);
    for (m, code, severity, a, msg, fixes, labels) in d {
        w.u32(u32_of(*m));
        w.str(code.as_str());
        w.u8(u8::from(*severity == Severity::Warning));
        encode_anchor(&mut w, a);
        w.str(msg);
        w.len_of(fixes);
        for f in fixes {
            w.str(&f.title);
            w.u8(u8::from(f.exact));
            w.len_of(&f.edits);
            for (m, a, lo, hi, text) in &f.edits {
                w.u32(u32_of(*m));
                encode_anchor(&mut w, a);
                w.u32(*lo);
                w.u32(*hi);
                w.str(text);
            }
        }
        write_labels(&mut w, labels);
    }
    w.bytes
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
