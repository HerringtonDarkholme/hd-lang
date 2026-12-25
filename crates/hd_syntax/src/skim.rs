//! A file's skeleton: its suites, its `use` lines, its code lines and the
//! hashes the driver keys its caches on. The syntax stage computes it
//! (`selfhost/src/syntax/skim.hd`) and gives it as one column.

use hd_base::{Hash128, hash128};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Type,
    Tests,
    Control,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyRange {
    pub header_start: u32,
    pub body_start: u32,
    pub body_end: u32,
    pub header_indent: u16,
    pub kind: HeaderKind,
}

#[derive(Clone, Debug, Default)]
pub struct HeaderSkeleton {
    pub source_hash: Hash128,
    pub api_text_hash: Hash128,
    /// The hash of what a template's check reads of its module.
    pub template_text_hash: Hash128,
    /// The hash of the code lines' contents: the source
    /// without plain comments, blank lines and trailing whitespace, so a
    /// comment edit keeps it.
    pub token_hash: Hash128,
    /// The start of each code line, in order.
    pub code_lines: Vec<u32>,
    pub bodies: Vec<BodyRange>,
    /// The byte range of each `use` line outside the `tests:` blocks, in
    /// order.
    pub uses: Vec<(u32, u32)>,
    /// The byte range of each `use` line inside a `tests:` block, in order.
    pub test_uses: Vec<(u32, u32)>,
    pub broken: bool,
}

impl HeaderSkeleton {
    /// The skeleton a stage gives as one column (`skeleton_words` of
    /// `selfhost/src/syntax/columns.hd`), of a source of `len` bytes, or
    /// `None` for words it never makes. The lexer's diagnostics say whether
    /// it is broken. cost: O(words), one copy of each list.
    pub(crate) fn of_column(words: &[u32], len: u32) -> Option<HeaderSkeleton> {
        let (head, rest) = words.split_first_chunk::<20>()?;
        let hash = |k: usize| {
            let word = |i: usize| u128::from(head[4 * k + i]) << (32 * i);
            Hash128(word(0) | word(1) | word(2) | word(3))
        };
        let [lines, bodies, uses, test_uses] = [16, 17, 18, 19].map(|k| head[k] as usize);
        let (code_lines, rest) = rest.split_at_checked(lines)?;
        let (body_words, rest) = rest.split_at_checked(bodies.checked_mul(5)?)?;
        let (use_words, test_words) = rest.split_at_checked(uses.checked_mul(2)?)?;
        if test_words.len() != test_uses.checked_mul(2)? || code_lines.iter().any(|at| *at > len) {
            return None;
        }
        let spans = |words: &[u32]| -> Option<Vec<(u32, u32)>> {
            let (pairs, _) = words.as_chunks::<2>();
            (pairs.iter())
                .map(|&[lo, hi]| (lo <= hi && hi <= len).then_some((lo, hi)))
                .collect()
        };
        let body = |&[header_start, body_start, body_end, indent, kind]: &[u32; 5]| {
            let ordered = header_start <= body_start && body_start <= body_end && body_end <= len;
            ordered.then_some(BodyRange {
                header_start,
                body_start,
                body_end,
                header_indent: u16::try_from(indent).ok()?,
                kind: *HEADER_KINDS.get(kind as usize)?,
            })
        };
        Some(HeaderSkeleton {
            source_hash: hash(0),
            api_text_hash: hash(1),
            template_text_hash: hash(2),
            token_hash: hash(3),
            code_lines: code_lines.to_vec(),
            bodies: body_words
                .as_chunks::<5>()
                .0
                .iter()
                .map(body)
                .collect::<Option<_>>()?,
            uses: spans(use_words)?,
            test_uses: spans(test_words)?,
            broken: false,
        })
    }

    /// The words [`Self::of_column`] reads.
    pub(crate) fn column(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for hash in [
            self.source_hash,
            self.api_text_hash,
            self.template_text_hash,
            self.token_hash,
        ] {
            let bytes = hash.0.to_le_bytes();
            let (words, _) = bytes.as_chunks::<4>();
            out.extend(words.iter().map(|w| u32::from_le_bytes(*w)));
        }
        let lists = [
            self.code_lines.len(),
            self.bodies.len(),
            self.uses.len(),
            self.test_uses.len(),
        ];
        out.extend(lists.map(|n| u32::try_from(n).unwrap_or(u32::MAX)));
        out.extend(&self.code_lines);
        for b in &self.bodies {
            let indent = u32::from(b.header_indent);
            out.extend([
                b.header_start,
                b.body_start,
                b.body_end,
                indent,
                b.kind as u32,
            ]);
        }
        for &(lo, hi) in self.uses.iter().chain(&self.test_uses) {
            out.extend([lo, hi]);
        }
        out
    }

    /// An empty file's.
    #[must_use]
    pub fn empty() -> HeaderSkeleton {
        let none = hash128(&[]);
        HeaderSkeleton {
            source_hash: none,
            api_text_hash: none,
            template_text_hash: none,
            token_hash: none,
            ..HeaderSkeleton::default()
        }
    }
}

/// Every [`HeaderKind`], at the number a stage gives it.
const HEADER_KINDS: [HeaderKind; 9] = [
    HeaderKind::Function,
    HeaderKind::Struct,
    HeaderKind::Enum,
    HeaderKind::Trait,
    HeaderKind::Impl,
    HeaderKind::Type,
    HeaderKind::Tests,
    HeaderKind::Control,
    HeaderKind::Other,
];
