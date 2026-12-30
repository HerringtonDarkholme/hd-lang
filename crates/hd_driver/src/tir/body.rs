//! Stored TIR body header helpers (`selfhost/src/tir/wire.hd`): the driver
//! never decodes a body's columns in Rust; it only hashes its content, slices
//! its outline prefix, or reads its syntax nodes for tooling.
//!
//! Precedent: a linker copies a section without reading it; rustc moves a
//! crate's encoded MIR as bytes and decodes a body where a pass reads it.
//!
//! Cost: a header read or outline slice is O(1); `tir_hash` is linear in the
//! covered bytes; `nodes` is linear in the instruction count.

use hd_base::wire::Reader;
use hd_base::{Hash128, NodeIdx, hash128};

use crate::tir::NONE;

/// A stored body starts with two words: how many bytes after them its hash
/// covers, which is all but the locations, and after how many its block
/// starts.
pub(crate) const HEADER: usize = 8;

/// What a body is the code of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BodyKind {
    Fn,
    Init,
    TestCase,
    Fact,
    Default,
    DeriveInstance,
    /// A structure handle's body (`annot.handle.constants`): no
    /// parameter, and its value is built once per instance, on the first
    /// call, then returned again by every later call.
    Handle,
}

/// Where the block has what the driver reads: the kind byte, where the
/// locations start, and the outline (a count and its words).
mod at {
    pub(super) const KIND: usize = 1;
    pub(super) const NODES: usize = 8;
    pub(super) const OUTLINE: usize = 12;
}

/// The words of the outline's head (`pkg.tir.body_ids.outline`).
mod seen {
    pub(super) const LEN: usize = 0;
    pub(super) const POISONED: usize = 3;
}

const KINDS: [BodyKind; 7] = [
    BodyKind::Fn,
    BodyKind::Init,
    BodyKind::TestCase,
    BodyKind::Fact,
    BodyKind::Default,
    BodyKind::DeriveInstance,
    BodyKind::Handle,
];

/// The word at byte `at`; `None` past the end.
fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// A column of words as a stage packs a stored body: a byte length, a count,
/// then each word in one, two, three or five bytes (`get_col` in
/// `selfhost/src/tir/wire.hd`).
fn packed(r: &mut Reader<'_>) -> Option<Vec<u32>> {
    let mut bytes = r.blob();
    if bytes.is_empty() {
        return r.ok().then(Vec::new);
    }
    let count = word(bytes, 0)? as usize;
    bytes = &bytes[4..];
    if count > bytes.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let (&lead, rest) = bytes.split_first()?;
        let size = match lead {
            0..=223 => {
                out.push(u32::from(lead));
                bytes = rest;
                continue;
            }
            224..=252 => {
                let (&low, rest) = rest.split_first()?;
                out.push(224 + (u32::from(lead - 224) << 8 | u32::from(low)));
                bytes = rest;
                continue;
            }
            253 => 0,
            254 => 2,
            255 => 4,
        };
        let (head, tail) = rest.split_at_checked(size)?;
        let mut le = [0; 4];
        le[..size].copy_from_slice(head);
        out.push(if size == 0 {
            NONE
        } else {
            u32::from_le_bytes(le)
        });
        bytes = tail;
    }
    bytes.is_empty().then_some(out)
}

fn nodes(r: &mut Reader<'_>, is_packed: bool) -> Option<Vec<NodeIdx>> {
    let words = if is_packed {
        packed(r)?
    } else {
        let n = r.count();
        (0..n).map(|_| r.u32()).collect()
    };
    (r.ok()).then(|| words.into_iter().map(NodeIdx::from_raw).collect())
}

/// The hash of all that a stored body's bytes hold but its syntax nodes: a
/// body moved in its file keeps it, and no reader of the hash's holder reads
/// a node of it.
#[must_use]
pub fn tir_hash(bytes: &[u8]) -> Hash128 {
    let covered = word(bytes, 0).and_then(|n| bytes.get(HEADER..)?.get(..n as usize));
    hash128(covered.unwrap_or(bytes))
}

/// The stable hashes of the paths that a stored body names, each with its
/// ancestors: the declarations a stored owned form records of the bodies its
/// passes read (#3342). It interns none, which keeps the run's path numbers
/// as a run without the read gives them. Cost: one hash per path row.
#[must_use]
pub fn path_hashes(bytes: &[u8]) -> Option<Vec<Hash128>> {
    crate::own::read_path_hashes(&mut Reader::new(bytes.get(HEADER..)?))
}

/// The kind of the body that `bytes` hold, and how many instructions it has;
/// `None` when they are malformed. Cost: its first words.
#[must_use]
pub fn outline(bytes: &[u8]) -> Option<(BodyKind, usize)> {
    let block = bytes.get(HEADER.checked_add(word(bytes, 4)? as usize)?..)?;
    let kind = *KINDS.get(usize::from(*block.get(at::KIND)?))?;
    Some((kind, word(block, at::OUTLINE + 4 + 4 * seen::LEN)? as usize))
}

/// The outline prefix of stored body `bytes`, without cloning or decoding the
/// whole body.
#[must_use]
pub fn outline_bytes(bytes: &[u8]) -> Option<&[u8]> {
    let block_at = HEADER.checked_add(word(bytes, 4)? as usize)?;
    let block = bytes.get(block_at..)?;
    let words = word(block, at::OUTLINE)? as usize;
    let end = block_at
        .checked_add(at::OUTLINE + 4)?
        .checked_add(words.checked_mul(4)?)?;
    bytes.get(..end)
}

/// What is read of a stored body without its tables: its kind, whether one
/// of its instructions stands for an error, and its locations.
#[derive(Clone, Copy, Debug)]
pub struct Stored<'b> {
    pub kind: BodyKind,
    pub poisoned: bool,
    bytes: &'b [u8],
    block: usize,
}

impl<'b> Stored<'b> {
    /// `None` when `bytes` are malformed.
    #[must_use]
    pub fn of(bytes: &'b [u8]) -> Option<Self> {
        let block = HEADER.checked_add(word(bytes, 4)? as usize)?;
        Some(Self {
            kind: *KINDS.get(usize::from(*bytes.get(block + at::KIND)?))?,
            poisoned: word(bytes, block + at::OUTLINE + 4 + 4 * seen::POISONED)? != 0,
            bytes,
            block,
        })
    }

    /// How many instructions the stored body has.
    #[must_use]
    pub fn len(&self) -> usize {
        word(self.bytes, self.block + at::OUTLINE + 4 + 4 * seen::LEN).unwrap_or_default() as usize
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Each instruction's syntax node.
    #[must_use]
    pub fn nodes(&self) -> Option<Vec<NodeIdx>> {
        let at = (self.block).checked_add(word(self.bytes, self.block + at::NODES)? as usize)?;
        let packed = *self.bytes.get(self.block)? == 0;
        nodes(&mut Reader::new(self.bytes.get(at..)?), packed)
    }
}
