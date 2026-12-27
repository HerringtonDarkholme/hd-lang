//! A body as the driver has it: the bytes a stage wrote, which it stores and
//! passes on and never decodes (`selfhost/src/tir/wire.hd` has the form).
//!
//! The bytes name each ID by its place in the body's own lists of IDs. The
//! driver keeps those lists as run IDs, so passing a body on writes the
//! lists as rows of the message's or the entry's tables and copies the rest.
//! Before the columns the bytes hold what the driver asks of a body: its
//! outline (`pkg.tir.body_ids.outline`).
//!
//! Precedent: a linker reads an object file's symbol table and relocations
//! and copies its sections; rustc moves a crate's encoded MIR as bytes and
//! decodes a body where a pass reads it.
//!
//! Cost: a body read or written costs its lists and one copy of its bytes, or
//! one pass over them for the store.

use std::sync::{Arc, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, NodeIdx, Symbol, hash128};
use hd_types::intern::{PathTable, ShardedInterner};
use hd_types::wire::{TableWriter, Tables};
use hd_types::{InternPool, Ty, TyList};

use crate::tir::pack::{pack, start, unpack};
use crate::tir::{NONE, u32_of};

/// A stored body starts with two words: how many bytes after them its hash
/// covers, which is all but the locations, and after how many its block
/// starts.
const HEADER: usize = 8;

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

/// Where a syntax node of a body stands, for a diagnostic: node `node` of
/// the parse of the module that holds the body's source. That is the
/// module of the body's item, but for a derive instance, whose body is
/// its template method's, checked at the opt-in
/// (`annot.template.instance`): its nodes are the template's, in the
/// module that declares the template (`annot.template.module`).
/// `NodeIdx::NONE` asks for the item's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceAt {
    pub item: DefId,
    /// Whether the body is a derive instance: its nodes are its
    /// template method's.
    pub derived: bool,
    pub node: NodeIdx,
}

impl SourceAt {
    /// Instruction `i` of `b`, a body of `item`.
    #[must_use]
    pub fn of(item: DefId, b: &Body, i: usize) -> Self {
        Self {
            item,
            derived: b.kind == BodyKind::DeriveInstance,
            node: b.node(i),
        }
    }

    /// The declaration of `item`.
    #[must_use]
    pub fn decl(item: DefId) -> Self {
        Self {
            item,
            derived: false,
            node: NodeIdx::NONE,
        }
    }
}

/// The run's tables, which name the IDs of a body.
pub type Names<'a> = (&'a InternPool, &'a PathTable, &'a ShardedInterner);

/// One body.
#[derive(Clone, Debug)]
pub struct Body {
    pub item: DefId,
    pub kind: BodyKind,
    /// As a stage gives and takes it: the header, its tables, its lists of
    /// IDs, then its block, no part of it packed.
    wire: Arc<[u8]>,
    /// Where the block starts.
    block: usize,
    /// Its lists, read when something first asks for a type of it.
    ids: OnceLock<Arc<Ids>>,
}

/// The IDs a body names, each once.
#[derive(Debug, Default)]
struct Ids {
    defs: Vec<DefId>,
    syms: Vec<Symbol>,
    types: Vec<Ty>,
    lists: Vec<TyList>,
}

/// Where the block has what the driver reads: the form's byte, the kind's, the
/// phase's and the instance mark's; the item; where the locations start; and
/// the outline, a count and its words.
mod at {
    pub(super) const KIND: usize = 1;
    pub(super) const PHASE: usize = 2;
    pub(super) const INSTANCE: usize = 3;
    pub(super) const NODES: usize = 8;
    pub(super) const OUTLINE: usize = 12;
}

/// The words of the outline's head (`pkg.tir.body_ids.outline`): counts, the
/// type of the result, whether an instruction stands for an error, and where
/// each part starts.
mod seen {
    pub(super) const LEN: usize = 0;
    pub(super) const POISONED: usize = 3;
    pub(super) const PARAMS: usize = 4;
    pub(super) const UNMADE: usize = 6;
    pub(super) const CLOSURES: usize = 9;
    /// The hash of which instructions share a syntax node, two words that only
    /// the hash of the body reads.
    pub(super) const HEAD: usize = 12;
}

/// The phase of a body that the ownership passes finished (`ELABORATED` in
/// `selfhost/src/tir/body.hd`).
const ELABORATED: u8 = 2;

const KINDS: [BodyKind; 7] = [
    BodyKind::Fn,
    BodyKind::Init,
    BodyKind::TestCase,
    BodyKind::Fact,
    BodyKind::Default,
    BodyKind::DeriveInstance,
    BodyKind::Handle,
];

/// A block's first byte: its columns are whole words, as a talk has them, or
/// it is such a block without its zeros ([`Body::stored`]). A stage writes 0
/// for the columns of a stored body (`Form` in `selfhost/src/tir/wire.hd`).
const PLAIN: u8 = 1;
const PACKED: u8 = 2;

/// The word at byte `at`; `None` past the end.
fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// Reads the rows of one list of IDs.
fn rows<T>(r: &mut Reader<'_>, id: impl Fn(u32) -> Option<T>) -> Option<Vec<T>> {
    let n = r.count();
    (0..n).map(|_| id(r.u32())).collect()
}

impl Ids {
    fn read(r: &mut Reader<'_>, t: &Tables) -> Option<Self> {
        Some(Self {
            defs: rows(r, |row| t.def(row))?,
            syms: rows(r, |row| t.sym(row))?,
            types: rows(r, |row| t.ty(row))?,
            lists: rows(r, |row| t.list(row))?,
        })
    }

    fn put(&self, t: &mut TableWriter<'_>, w: &mut Writer) {
        w.len_of(&self.defs);
        for &def in &self.defs {
            w.u32(t.def(def));
        }
        w.len_of(&self.syms);
        for &sym in &self.syms {
            w.u32(t.sym(sym));
        }
        w.len_of(&self.types);
        for &ty in &self.types {
            w.u32(t.ty(ty));
        }
        w.len_of(&self.lists);
        for &list in &self.lists {
            w.u32(t.list(list));
        }
    }
}

impl Body {
    /// The body of `item` that `bytes` hold, as a stage gave it or the store
    /// keeps it ([`Self::stored`]); `None` when they are malformed. It reads
    /// no table. Cost: one copy of them.
    #[must_use]
    pub fn of(item: DefId, bytes: &[u8]) -> Option<Self> {
        let block = HEADER.checked_add(word(bytes, 4)? as usize)?;
        let wire: Arc<[u8]> = if bytes.get(block)? == &PACKED {
            let mut r = Reader::new(&bytes[block + 1..]);
            let mut plain = bytes[..block].to_vec();
            unpack(&mut r, &mut plain)?;
            let nodes = plain.len();
            unpack(&mut r, &mut plain)?;
            plain[..4].copy_from_slice(&u32_of(nodes - HEADER).to_le_bytes());
            r.at_end().then(|| plain.into())?
        } else {
            bytes.into()
        };
        let at = |at| word(&wire, block + at);
        let kind = *KINDS.get(usize::from(*wire.get(block + at::KIND)?))?;
        let words = at(at::OUTLINE)? as usize;
        let columns = words.checked_mul(4)?.checked_add(at::OUTLINE + 4)?;
        let nodes = at(at::NODES)? as usize;
        (words >= seen::HEAD && columns <= nodes && nodes <= wire.len() - block).then(|| Self {
            item,
            kind,
            wire,
            block,
            ids: OnceLock::new(),
        })
    }

    /// The body that `bytes` hold, with its item and its IDs, which its tables
    /// say.
    #[must_use]
    pub fn read(bytes: &[u8], names: Names<'_>) -> Option<Self> {
        let mut body = Self::of(DefId::from_raw(0), bytes)?;
        let ids = body.read_ids(names)?;
        body.item = *ids.defs.get(word(body.block(), 4)? as usize)?;
        body.ids = OnceLock::from(Arc::new(ids));
        Some(body)
    }

    fn read_ids(&self, (pool, paths, syms): Names<'_>) -> Option<Ids> {
        let mut r = Reader::new(self.wire.get(HEADER..self.block)?);
        let t = Tables::read(&mut r, pool, paths, syms)?;
        let ids = Ids::read(&mut r, &t)?;
        (r.ok() && r.at_end()).then_some(ids)
    }

    /// Its IDs; none where its tables do not read, which a stage that read it
    /// has said.
    fn ids(&self, names: Names<'_>) -> &Ids {
        (self.ids).get_or_init(|| Arc::new(self.read_ids(names).unwrap_or_default()))
    }

    fn block(&self) -> &[u8] {
        self.wire.get(self.block..).unwrap_or_default()
    }

    /// The body as a stage reads it (`pkg.tir.wire.read_body`).
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.wire
    }

    /// The body as the store keeps it, which hashes, writes and reads back
    /// each byte.
    #[must_use]
    pub fn stored(&self) -> Vec<u8> {
        if self.block().first() != Some(&PLAIN) {
            return self.wire.to_vec();
        }
        // The syntax nodes apart, since the body's hash ends before them.
        let (code, nodes) = self.block().split_at(self.nodes_at());
        let mut w = Writer::default();
        w.bytes.extend_from_slice(&self.wire[..self.block]);
        w.u8(PACKED);
        pack(code, &mut w);
        let end = w.bytes.len();
        pack(nodes, &mut w);
        w.bytes[..4].copy_from_slice(&u32_of(end - HEADER).to_le_bytes());
        w.bytes
    }

    /// Writes the body against `t`, the tables that several bodies may share,
    /// as `pkg.tir.wire.read_body_in` reads it. So a type, a path or a name
    /// that many bodies name is written once.
    pub fn put(&self, names: Names<'_>, t: &mut TableWriter<'_>, w: &mut Writer) {
        self.ids(names).put(t, w);
        w.blob(self.block());
    }

    /// Word `k` of the outline, whose head [`Self::of`] found.
    fn seen(&self, k: usize) -> u32 {
        word(self.block(), at::OUTLINE + 4 + 4 * k).unwrap_or(NONE)
    }

    fn nodes_at(&self) -> usize {
        word(self.block(), at::NODES).unwrap_or_default() as usize
    }

    /// How many instructions it has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.seen(seen::LEN) as usize
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Where the rows of a part of the outline are, and how many it has.
    fn part(&self, head: usize) -> (usize, usize) {
        let at = self.seen(head) as usize;
        (at + 1, self.seen(at) as usize)
    }

    /// The locals of its own parameters, the receiver first, each with its
    /// type; a closure's are its sub-body's.
    pub fn params(&self, names: Names<'_>) -> impl Iterator<Item = (u32, Ty)> + '_ {
        let (at, n) = self.part(seen::PARAMS);
        let types = &self.ids(names).types;
        let ty = |place: u32| types.get(place as usize).copied();
        let row = move |k| Some((self.seen(k), ty(self.seen(k + 1))?));
        (0..n).map_while(move |k| row(at + 2 * k))
    }

    /// The sub-bodies of its generic local functions that no code of it
    /// takes at type arguments.
    pub fn unmade(&self) -> impl Iterator<Item = u32> + '_ {
        let (at, n) = self.part(seen::UNMADE);
        (at..at + n).map(|k| self.seen(k))
    }

    /// What the closure literal of sub-body `sub` captures, each a type and
    /// whether it is a cell that the closure shares and, of those, one of its
    /// maker's frame.
    #[must_use]
    pub fn captures(&self, names: Names<'_>, sub: u32) -> Option<Vec<(Ty, Capture)>> {
        let types = &self.ids(names).types;
        let (at, subs) = self.part(seen::CLOSURES);
        let sub = usize::try_from(sub).ok().filter(|&sub| sub < subs)?;
        // The head is at word 0, so no literal is.
        let at = Some(self.seen(at + sub) as usize).filter(|&at| at != 0)?;
        let one = |c| {
            let mode = match self.seen(at + 2 + 2 * c) {
                2 => Capture::Cell,
                3 => Capture::Frame,
                _ => Capture::Value,
            };
            let ty = types.get(self.seen(at + 1 + 2 * c) as usize)?;
            Some((*ty, mode))
        };
        (0..self.seen(at) as usize).map(one).collect()
    }

    /// Whether the ownership passes finished it.
    #[must_use]
    pub fn elaborated(&self) -> bool {
        self.block().get(at::PHASE) == Some(&ELABORATED)
    }

    /// Whether it is one instance's body, not a generic item's own.
    #[must_use]
    pub fn instance(&self) -> bool {
        self.block().get(at::INSTANCE) == Some(&1)
    }

    /// The syntax node of each instruction.
    #[must_use]
    pub fn nodes(&self) -> Vec<NodeIdx> {
        let packed = self.block().first() == Some(&0);
        let mut r = Reader::new(self.block().get(self.nodes_at()..).unwrap_or_default());
        nodes(&mut r, packed).unwrap_or_default()
    }

    /// The syntax node of instruction `i`; none past the last.
    #[must_use]
    pub fn node(&self, i: usize) -> NodeIdx {
        if self.block().first() == Some(&0) {
            return self.nodes().get(i).copied().unwrap_or(NodeIdx::NONE);
        }
        (i < self.len())
            .then(|| word(self.block(), self.nodes_at() + 4 + 4 * i))
            .flatten()
            .map_or(NodeIdx::NONE, NodeIdx::from_raw)
    }
}

/// How a closure holds what it captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
    /// The value itself.
    Value,
    /// A counted cell that the closure shares with its maker.
    Cell,
    /// A cell in its maker's frame, which the closure never outlives: its
    /// address counts nothing.
    Frame,
}

/// A column of words as a stage packs a stored body: a byte length, a count,
/// then each word in one, three or five bytes (`get_col` in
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
            0..=252 => {
                out.push(u32::from(lead));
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
    Tables::read_path_hashes(&mut Reader::new(bytes.get(HEADER..)?))
}

/// The kind of the body that `bytes` hold, as [`Body::stored`] wrote them, and
/// how many instructions it has; `None` when they are malformed. Cost: its
/// first words.
#[must_use]
pub fn outline(bytes: &[u8]) -> Option<(BodyKind, usize)> {
    let block = bytes.get(HEADER.checked_add(word(bytes, 4)? as usize)?..)?;
    let of = |block: &[u8]| {
        let kind = *KINDS.get(usize::from(*block.get(at::KIND)?))?;
        Some((kind, word(block, at::OUTLINE + 4 + 4 * seen::LEN)? as usize))
    };
    if block.first() != Some(&PACKED) {
        return of(block);
    }
    of(&start::<3>(&mut Reader::new(&block[1..]))?.concat())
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
        // No stage packs a block.
        if bytes.get(block)? == &PACKED {
            return None;
        }
        Some(Self {
            kind: *KINDS.get(usize::from(*bytes.get(block + at::KIND)?))?,
            poisoned: word(bytes, block + at::OUTLINE + 4 + 4 * seen::POISONED)? != 0,
            bytes,
            block,
        })
    }

    /// Each instruction's syntax node.
    #[must_use]
    pub fn nodes(&self) -> Option<Vec<NodeIdx>> {
        let at = (self.block).checked_add(word(self.bytes, self.block + at::NODES)? as usize)?;
        let packed = *self.bytes.get(self.block)? == 0;
        nodes(&mut Reader::new(self.bytes.get(at..)?), packed)
    }
}

#[cfg(test)]
mod tests {
    use super::{Body, BodyKind, HEADER, PLAIN, at, outline, seen, tir_hash, u32_of};
    use hd_base::wire::Writer;
    use hd_base::{DefId, hash128};

    /// A body of no name, whose columns are `columns` whole words and whose
    /// syntax nodes are `nodes`, as a stage gives it.
    fn told(columns: u32, nodes: &[u32]) -> Vec<u8> {
        let tables = [0; 32];
        let mut w = Writer::default();
        w.u32(0);
        w.len_of(&tables);
        w.bytes.extend_from_slice(&tables);
        let block = w.bytes.len();
        w.bytes.extend_from_slice(&[PLAIN, 0, 0, 0]);
        w.u32(0);
        w.u32(0);
        w.len_of(&[0; seen::HEAD]);
        for k in 0..seen::HEAD {
            w.u32(if k == seen::LEN { columns } else { 0 });
        }
        for c in 0..columns {
            w.u32(c % 200);
        }
        let end = w.bytes.len();
        let places = [(0, end - HEADER), (block + at::NODES, end - block)];
        for (at, n) in places {
            w.bytes[at..at + 4].copy_from_slice(&u32_of(n).to_le_bytes());
        }
        for &n in nodes {
            w.u32(n);
        }
        w.bytes
    }

    #[test]
    fn the_store_keeps_a_body_without_its_zeros() {
        let read = |bytes: &[u8]| Body::of(DefId::from_raw(1), bytes);
        let whole = told(1000, &[5, 6]);
        let body = read(&whole).expect("a stage's body");
        let wire = body.stored();
        assert!(wire.len() * 2 < whole.len());
        for bytes in [&wire, &whole] {
            assert_eq!(outline(bytes), Some((BodyKind::Fn, 1000)));
            assert_eq!(outline(&bytes[..HEADER + 2]), None);
        }
        assert_eq!(read(&wire).expect("it reads back").bytes(), whole);
        // Neither form's hash covers a syntax node.
        let other = read(&told(1000, &[8, 9])).expect("a moved one").stored();
        assert_ne!(other, wire);
        assert_eq!(tir_hash(&other), tir_hash(&wire));
        assert_ne!(tir_hash(&wire), hash128(&wire));
        for end in 0..wire.len() {
            assert!(read(&wire[..end]).is_none(), "{end}");
        }
    }
}
