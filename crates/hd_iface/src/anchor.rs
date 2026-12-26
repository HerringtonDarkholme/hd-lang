//! Declaration-relative source positions for interface items
//! (`docs/compiler/data-structures.md` §3.7 "Token anchors", `crates/hd_iface/DESIGN.md`
//! §4.10 `anchors`). A unit interface keeps no byte offsets: an anchor
//! names the top-level declaration by its place among the file's
//! declarations, an optional member of its block, and a token range inside
//! that node. Whitespace and comments are not tokens, and a function body
//! can change without moving a header token, so an edit that leaves the
//! API text alone leaves every anchor valid. Anchors sit outside every API
//! hash; they only place diagnostics.
//!
//! Slots: 0 is the item's header; for functions, methods, data and enum
//! items slot `1 + i` is the `i`-th written type position, in the order
//! stage B checks them (parameters then result, or fields in order); a
//! newtype's slot 1 is its base type and an alias's its target.

use hd_base::{DefId, Span};
use hd_syntax::{NodeRef, SyntaxKind};

use crate::view::Src;

/// A token range inside a declaration or one of its block members.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// Index among the root's children.
    pub decl: u32,
    /// 0 for the declaration itself, else 1 + the index among its block's children.
    pub member: u32,
    /// First token, counted from the first token of the declaration or member.
    pub tok: u32,
    /// Number of tokens.
    pub count: u32,
}

/// `(item, slot, anchor)` rows of one module.
pub(crate) type Anchors = Vec<(DefId, u32, Anchor)>;

/// `Anchor::decl` of a raw byte range: `tok` is its start and `count` its end.
/// For spans outside every declaration, such as a whole-file span.
pub(crate) const RAW: u32 = u32::MAX;

/// Source-position lookup for many diagnostics in one parsed file. Declarations
/// are indexed once; a declaration's members are indexed only on first use.
/// Like rustc's `SourceMap`, ordered source endpoints use binary search.
/// Initialization is linear in the declaration/header/member nodes read once;
/// an anchor resolves in O(1), and a span anchors in O(log declarations +
/// log members + log tokens). No walk depends on expression nesting.
pub struct SpanIndex {
    decls: SpanChildren,
    members: Vec<std::sync::OnceLock<SpanChildren>>,
    #[cfg(test)]
    work: std::sync::atomic::AtomicUsize,
}

struct SpanChildren {
    nodes: Vec<hd_base::NodeIdx>,
    /// Valid endpoints only; raw node ordinals remain in `nodes` for replay.
    ends: Vec<(u32, usize)>,
}

impl SpanChildren {
    fn new<'t>(src: &Src<'t>, nodes: impl Iterator<Item = NodeRef<'t>>) -> Self {
        let nodes: Vec<_> = nodes.map(NodeRef::index).collect();
        let ends = nodes
            .iter()
            .enumerate()
            .filter_map(|(ordinal, &id)| {
                let node = src.parse.tree.node(id);
                src.tkind(src.first(node))?;
                src.tkind(src.last(node))?;
                Some((src.parse.tokens.span(src.last(node)).1, ordinal))
            })
            .collect();
        Self { nodes, ends }
    }

    fn cover<'t>(
        &self,
        src: &Src<'t>,
        lo: u32,
        hi: u32,
        mut probe: impl FnMut(),
    ) -> Option<(usize, NodeRef<'t>)> {
        if lo >= hi {
            return None;
        }
        let i = self.ends.partition_point(|&(end, _)| {
            probe();
            end < hi
        });
        let &(_, ordinal) = self.ends.get(i)?;
        let node = src.parse.tree.node(self.nodes[ordinal]);
        (src.parse.tokens.span(src.first(node)).0 <= lo).then_some((ordinal, node))
    }
}

impl SpanIndex {
    #[must_use]
    pub fn new(src: &Src<'_>) -> Self {
        let decls = SpanChildren::new(src, src.root().children());
        let members = (0..decls.nodes.len())
            .map(|_| std::sync::OnceLock::new())
            .collect();
        Self {
            #[cfg(test)]
            work: std::sync::atomic::AtomicUsize::new(decls.nodes.len()),
            decls,
            members,
        }
    }

    fn members(&self, src: &Src<'_>, decl: usize) -> &SpanChildren {
        self.members[decl].get_or_init(|| {
            let node = src.parse.tree.node(self.decls.nodes[decl]);
            let block = Src::child(node, SyntaxKind::Block);
            let children = SpanChildren::new(src, block.into_iter().flat_map(NodeRef::children));
            #[cfg(test)]
            {
                self.work
                    .fetch_add(children.nodes.len(), std::sync::atomic::Ordering::Relaxed);
            }
            children
        })
    }

    #[must_use]
    pub fn of_span(&self, src: &Src<'_>, lo: u32, hi: u32) -> Anchor {
        let raw = Anchor {
            decl: RAW,
            member: 0,
            tok: lo,
            count: hi,
        };
        let Some((decl, node)) = self.decls.cover(src, lo, hi, || {
            #[cfg(test)]
            {
                self.work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }) else {
            return raw;
        };
        let (member, base) = self
            .members(src, decl)
            .cover(src, lo, hi, || {
                #[cfg(test)]
                {
                    self.work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            })
            .map_or((0, node), |(i, child)| (i + 1, child));
        let first = src.first(base).raw() as usize;
        let last = src.last(base).raw() as usize;
        let toks = &src.parse.tokens;
        let low = toks.end[first..=last].partition_point(|&end| {
            #[cfg(test)]
            {
                self.work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            end <= lo
        });
        let t_lo = first + low;
        if t_lo > last {
            return raw;
        }
        let n = toks.start[t_lo..=last].partition_point(|&start| {
            #[cfg(test)]
            {
                self.work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            start < hi
        });
        if n == 0 {
            return raw;
        }
        Anchor {
            decl: u32::try_from(decl).unwrap_or(RAW),
            member: u32::try_from(member).unwrap_or(0),
            tok: u32::try_from(t_lo - first).unwrap_or(0),
            count: u32::try_from(n).unwrap_or(0),
        }
    }

    #[must_use]
    pub fn resolve(&self, src: &Src<'_>, a: &Anchor) -> Option<Span> {
        #[cfg(test)]
        {
            self.work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if a.decl == RAW {
            return Some(Span {
                file: src.file,
                lo: a.tok,
                hi: a.count,
            });
        }
        let decl = a.decl as usize;
        let mut node = *self.decls.nodes.get(decl)?;
        if a.member != 0 {
            node = *self.members(src, decl).nodes.get(a.member as usize - 1)?;
        }
        let base = src.parse.tree.node(node);
        let lo = hd_base::TokenIdx::from_raw(src.first(base).raw().checked_add(a.tok)?);
        let hi = hd_base::TokenIdx::from_raw(lo.raw().checked_add(a.count.checked_sub(1)?)?);
        src.tkind(lo)?;
        src.tkind(hi)?;
        Some(Span {
            file: src.file,
            lo: src.parse.tokens.span(lo).0,
            hi: src.parse.tokens.span(hi).1,
        })
    }
}

/// The span an anchor names in the file it was taken from.
#[must_use]
pub fn resolve(src: &Src<'_>, a: &Anchor) -> Option<Span> {
    if a.decl == RAW {
        return Some(Span {
            file: src.file,
            lo: a.tok,
            hi: a.count,
        });
    }
    let decl = src.root().children().nth(a.decl as usize)?;
    let base = match a.member {
        0 => decl,
        m => Src::child(decl, SyntaxKind::Block)?
            .children()
            .nth(m as usize - 1)?,
    };
    let lo = hd_base::TokenIdx::from_raw(src.first(base).raw().checked_add(a.tok)?);
    let hi = hd_base::TokenIdx::from_raw(lo.raw().checked_add(a.count.checked_sub(1)?)?);
    src.tkind(lo)?;
    src.tkind(hi)?;
    Some(Span {
        file: src.file,
        lo: src.parse.tokens.span(lo).0,
        hi: src.parse.tokens.span(hi).1,
    })
}

const WORDS: usize = 7;

/// Decodes a section; `None` when it is malformed (a cache miss).
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Vec<(u32, u32, u32, Anchor)>> {
    let word = |i: usize| -> Option<u32> {
        let b = bytes.get(i * 4..i * 4 + 4)?;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    };
    let n = word(0)? as usize;
    if bytes.len() != 4 + n * WORDS * 4 {
        return None;
    }
    (0..n)
        .map(|r| {
            let w = |k: usize| word(1 + r * WORDS + k);
            Some((
                w(0)?,
                w(1)?,
                w(2)?,
                Anchor {
                    decl: w(3)?,
                    member: w(4)?,
                    tok: w(5)?,
                    count: w(6)?,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Anchor, decode};

    #[test]
    fn indexed_spans_resolve_to_the_span_they_anchor() {
        use crate::Src;
        use hd_base::FileId;
        for text in [
            include_str!("../tests/all/inputs/trait_queries.hd"),
            include_str!("../tests/all/inputs/anchor_index.hd"),
        ] {
            let parsed = hd_testkit::parse(text.as_bytes());
            assert!(parsed.diagnostics.is_empty());
            let src = Src {
                parse: &parsed,
                text,
                file: FileId::from_raw(0),
            };
            let index = super::SpanIndex::new(&src);
            // Every syntax node, including whole declarations, fields,
            // method signatures and bodies, resolves back to its own span.
            for node in src.root().descendants() {
                if src.tkind(src.first(node)).is_none() || src.tkind(src.last(node)).is_none() {
                    continue;
                }
                let lo = parsed.tokens.span(src.first(node)).0;
                let hi = parsed.tokens.span(src.last(node)).1;
                let a = index.of_span(&src, lo, hi);
                let span = hd_base::Span {
                    file: src.file,
                    lo,
                    hi,
                };
                assert_eq!(index.resolve(&src, &a), Some(span), "{lo}..{hi}");
                assert_eq!(index.resolve(&src, &a), super::resolve(&src, &a));
            }
        }
    }

    #[test]
    fn indexed_span_work_is_logarithmic_in_width_and_independent_of_native_depth() {
        use crate::Src;
        use hd_base::FileId;
        const TEMPLATE: &str = include_str!("../tests/all/inputs/anchor_index.hd");
        let layer = TEMPLATE
            .lines()
            .find_map(|line| line.split_once(": ").map(|(_, ty)| ty))
            .expect("field type");
        let comparisons = |n: usize| n.checked_ilog2().map_or(1, |n| n as usize + 2);
        for width in [100, 1000] {
            for depth in [1, 20] {
                let mut ty = "i32".to_owned();
                for _ in 0..depth {
                    ty = layer.replace("i32", &ty);
                }
                let unit = TEMPLATE.replace(layer, &ty);
                let text: String = (0..width)
                    .map(|i| unit.replace("ItemMARK", &format!("Item{i}")))
                    .collect();
                let parsed = hd_testkit::parse(text.as_bytes());
                assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
                let src = Src {
                    parse: &parsed,
                    text: &text,
                    file: FileId::from_raw(0),
                };
                let index = super::SpanIndex::new(&src);
                let mut bound = width;
                for decl in src.root().children() {
                    let first = src.first(decl);
                    let last = src.last(decl);
                    let lo = parsed.tokens.span(first).0;
                    let hi = parsed.tokens.span(last).1;
                    let anchor = index.of_span(&src, lo, hi);
                    let span = index.resolve(&src, &anchor).expect("source anchor");
                    assert_eq!((span.lo, span.hi), (lo, hi));
                    // One member indexed once, then bounded binary searches
                    // over declarations, members and this declaration's tokens.
                    let tokens = (last.raw() - first.raw() + 1) as usize;
                    bound += 1 + comparisons(width) + comparisons(1) + 2 * comparisons(tokens) + 1;
                }
                let work = index.work.load(std::sync::atomic::Ordering::Relaxed);
                eprintln!("anchor index: width={width} depth={depth} work={work} bound={bound}");
                assert!(
                    work <= bound,
                    "width {width}, depth {depth}: {work} > {bound}"
                );
                assert_eq!(index.decls.nodes.len(), width);
            }
        }
    }

    #[test]
    fn section_round_trips_and_rejects_truncation() {
        let a = Anchor {
            decl: 3,
            member: 2,
            tok: 5,
            count: 4,
        };
        let rows = vec![(1, 0, 2, a), (7, 1, 0, a)];
        let mut w = hd_base::wire::Writer::default();
        w.len_of(&rows);
        for (k, def, slot, at) in &rows {
            for word in [*k, *def, *slot, at.decl, at.member, at.tok, at.count] {
                w.u32(word);
            }
        }
        let bytes = w.bytes;
        assert_eq!(decode(&bytes), Some(rows));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[]), None);
    }
}
