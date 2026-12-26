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

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, NodeIdx, PathId, StageResult, Symbol, hash128};
use hd_intern::{PathTable, ShardedInterner};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{InternPool, Ty, TyList};

use crate::pack::{pack, unpack};
use crate::{NONE, u32_of};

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
    ids: Arc<Ids>,
    /// From the form's byte to the last location.
    block: Arc<[u8]>,
    /// What whoever reads the body changes in it first.
    edits: Option<Arc<Edits>>,
}

/// The IDs a body names, each once.
#[derive(Debug, Default)]
struct Ids {
    defs: Vec<DefId>,
    syms: Vec<Symbol>,
    types: Vec<Ty>,
    lists: Vec<TyList>,
}

/// How a body differs from its bytes (`pkg.tir.edits`, which makes the
/// changes and says what each is for).
#[derive(Clone, Debug, Default)]
pub struct Edits {
    /// The functions that take a record of their caller's place, in a body of
    /// a fetched package.
    pub foreign: hd_base::HashSet<DefId>,
    /// A function whose calls run another.
    pub instead: Option<(DefId, DefId)>,
    /// One step of a module cycle's initialization: its item, and the
    /// instructions of the root block that it runs.
    pub step: Option<(DefId, std::ops::Range<u32>)>,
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
    pub(super) const VALUES: usize = 1;
    pub(super) const RET: usize = 2;
    pub(super) const POISONED: usize = 3;
    pub(super) const PARAMS: usize = 4;
    pub(super) const FALLBACK: usize = 5;
    pub(super) const TAKEN: usize = 6;
    pub(super) const UNMADE: usize = 7;
    pub(super) const SCALARS: usize = 8;
    pub(super) const CONSTANTS: usize = 9;
    pub(super) const GLOBALS: usize = 10;
    pub(super) const CLOSURES: usize = 11;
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

/// The bytes of a body with its own tables, whose block starts at `block` and
/// whose hash ends at `end`.
fn whole(mut w: Writer, block: usize, end: usize) -> Vec<u8> {
    w.bytes[..4].copy_from_slice(&u32_of(end - HEADER).to_le_bytes());
    w.bytes[4..HEADER].copy_from_slice(&u32_of(block - HEADER).to_le_bytes());
    w.bytes
}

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

    fn put(&self, t: &mut TableWriter<'_>, w: &mut Writer) -> StageResult<()> {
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
            w.u32(t.ty(ty)?);
        }
        w.len_of(&self.lists);
        for &list in &self.lists {
            w.u32(t.list(list)?);
        }
        Ok(())
    }

    /// The place of `def`; `None` for one that the body does not name.
    fn place(&self, def: DefId) -> Option<u32> {
        self.defs.iter().position(|&d| d == def).map(u32_of)
    }
}

impl Edits {
    /// As `pkg.tir.edits.read_edits` reads them. A function that the body
    /// does not name changes nothing.
    fn put(&self, ids: &Ids, t: &mut TableWriter<'_>, w: &mut Writer) {
        let foreign: Vec<u32> = (0u32..)
            .zip(&ids.defs)
            .filter(|(_, def)| self.foreign.contains(def))
            .map(|(place, _)| place)
            .collect();
        let instead = (self.instead).and_then(|(from, to)| Some((ids.place(from)?, to)));
        w.u8(u8::from(!foreign.is_empty())
            | u8::from(instead.is_some()) << 1
            | u8::from(self.step.is_some()) << 2);
        if !foreign.is_empty() {
            w.len_of(&foreign);
            for &place in &foreign {
                w.u32(place);
            }
        }
        if let Some((from, to)) = instead {
            w.u32(from);
            w.u32(t.def(to));
        }
        if let Some((item, run)) = &self.step {
            w.u32(t.def(*item));
            w.u32(run.start);
            w.u32(run.end);
        }
    }
}

impl Body {
    /// The body whose lists of IDs `r` is at, and whose block `block` takes
    /// from it.
    fn parts(
        r: &mut Reader<'_>,
        t: &Tables,
        block: impl FnOnce(&mut Reader<'_>) -> Option<Arc<[u8]>>,
    ) -> Option<Self> {
        let ids = Ids::read(r, t)?;
        // No stage and no entry has edits: they are of the message that the
        // driver writes.
        if r.u8() != 0 {
            return None;
        }
        let block = block(r)?;
        let kind = *KINDS.get(usize::from(*block.get(at::KIND)?))?;
        let item = *ids.defs.get(word(&block, 4)? as usize)?;
        let words = word(&block, at::OUTLINE)? as usize;
        let columns = words.checked_mul(4)?.checked_add(at::OUTLINE + 4)?;
        let nodes = word(&block, at::NODES)? as usize;
        (r.ok() && words >= seen::HEAD && columns <= nodes && nodes <= block.len()).then(|| Self {
            item,
            kind,
            ids: Arc::new(ids),
            block,
            edits: None,
        })
    }

    /// Reads a body of a talk; `None` when it does not read, or `told` is not
    /// what its writer had.
    pub fn read_told(
        r: &mut Reader<'_>,
        (pool, paths, syms): Names<'_>,
        told: &mut Told,
    ) -> Option<Self> {
        if r.u32() as usize != told.types().len() {
            return None;
        }
        let mut made = Vec::new();
        let t = Tables::read_making(r, pool, paths, syms, told.types(), &mut made)?;
        let body = Self::parts(r, &t, |r| Some(r.blob().into()))?;
        told.learn(&made);
        Some(body)
    }

    /// Writes the body into a talk, as `pkg.tir.wire.read_told_body` reads it.
    ///
    /// # Errors
    /// A type of it has no wire form; then nothing is written.
    pub fn tell(
        &self,
        (pool, paths, syms): Names<'_>,
        told: &mut Told,
        w: &mut Writer,
    ) -> StageResult<()> {
        let mut t = TableWriter::new(pool, paths, syms).telling(told);
        let mut body = Writer::default();
        self.put(&mut t, &mut body)?;
        w.u32(u32_of(told.types().len()));
        t.write(w);
        w.bytes.extend_from_slice(&body.bytes);
        let made = t.made();
        told.learn(&made);
        Ok(())
    }

    /// Writes the body against `t`, the tables that several bodies may share,
    /// as `pkg.tir.wire.read_body_in` reads it. So a type, a path or a name
    /// that many bodies name is written once.
    ///
    /// # Errors
    /// As [`Self::tell`]; `t` may then hold rows that no body names, and `w` a
    /// part of the body.
    pub fn put(&self, t: &mut TableWriter<'_>, w: &mut Writer) -> StageResult<()> {
        self.put_ids(t, w)?;
        w.blob(&self.block);
        Ok(())
    }

    fn put_ids(&self, t: &mut TableWriter<'_>, w: &mut Writer) -> StageResult<()> {
        self.ids.put(t, w)?;
        match &self.edits {
            Some(edits) => edits.put(&self.ids, t, w),
            None => w.u8(0),
        }
        Ok(())
    }

    /// The body with its own tables, as a view's stage reads it.
    ///
    /// # Errors
    /// A type of it has no wire form.
    pub fn write(&self, names: Names<'_>) -> StageResult<Vec<u8>> {
        let (mut w, block, _) = self.head(names, &[])?;
        w.bytes.extend_from_slice(&self.block);
        Ok(whole(w, block, block + self.nodes_at()))
    }

    /// The body as the store keeps it, which hashes, writes and reads back
    /// each byte, and the paths it names. It names each of `known`, types
    /// that the entry's key holds, by its place there.
    ///
    /// # Errors
    /// As [`Self::write`].
    pub fn stored(&self, tables: Names<'_>, known: &[Ty]) -> StageResult<(Vec<u8>, Vec<PathId>)> {
        let (mut w, block, named) = self.head(tables, known)?;
        if self.block.first() != Some(&PLAIN) {
            w.bytes.extend_from_slice(&self.block);
            return Ok((whole(w, block, block + self.nodes_at()), named));
        }
        // The syntax nodes apart, since the body's hash ends before them.
        let (code, nodes) = self.block.split_at(self.nodes_at());
        w.u8(PACKED);
        pack(code, &mut w);
        let end = w.bytes.len();
        pack(nodes, &mut w);
        Ok((whole(w, block, end), named))
    }

    /// The paths that the body names. Cost: its tables, and no instruction.
    ///
    /// # Errors
    /// As [`Self::write`].
    pub fn paths(&self, (pool, paths, syms): Names<'_>) -> StageResult<Vec<PathId>> {
        let mut t = TableWriter::new(pool, paths, syms);
        self.put_ids(&mut t, &mut Writer::default())?;
        Ok(t.paths().collect())
    }

    /// What comes before the block of a body with its own tables, room for the
    /// header, the tables and its lists of IDs; where the block starts; and
    /// the paths it names.
    fn head(
        &self,
        (pool, paths, syms): Names<'_>,
        known: &[Ty],
    ) -> StageResult<(Writer, usize, Vec<PathId>)> {
        let mut t = TableWriter::new(pool, paths, syms).knowing(known);
        let mut lists = Writer::default();
        self.put_ids(&mut t, &mut lists)?;
        let mut w = Writer::default();
        w.bytes.resize(HEADER, 0);
        t.write(&mut w);
        w.bytes.extend_from_slice(&lists.bytes);
        let block = w.bytes.len();
        Ok((w, block, t.paths().collect()))
    }

    /// Reads what [`Self::stored`] or a stage's `write_body` wrote, with the
    /// paths its tables name, in the same order; `None` when it does not
    /// read, which an entry's reader takes for a miss.
    #[must_use]
    pub fn read(
        bytes: &[u8],
        (pool, paths, syms): Names<'_>,
        known: &[Ty],
    ) -> Option<(Self, Vec<PathId>)> {
        let mut r = Reader::new(bytes.get(HEADER..)?);
        let t = Tables::read_knowing(&mut r, pool, paths, syms, known)?;
        let body = Self::parts(&mut r, &t, |r| {
            if bytes.get(HEADER + r.pos()) != Some(&PACKED) {
                return Some(r.take(bytes.len() - HEADER - r.pos()).into());
            }
            r.u8();
            let mut plain = Vec::new();
            unpack(r, &mut plain)?;
            unpack(r, &mut plain)?;
            r.at_end().then(|| plain.into())
        })?;
        Some((body, t.paths))
    }

    /// The body with what `edit` adds to how whoever reads it changes it.
    #[must_use]
    pub fn edited(mut self, edit: impl FnOnce(&mut Edits)) -> Self {
        let mut edits = self.edits.take().map_or_default(Arc::unwrap_or_clone);
        edit(&mut edits);
        if let Some((item, _)) = &edits.step {
            self.item = *item;
        }
        self.edits = Some(Arc::new(edits));
        self
    }

    /// Whether the body names `def` anywhere.
    #[must_use]
    pub fn names(&self, def: DefId) -> bool {
        self.ids.place(def).is_some()
    }

    /// Every definition that the body names.
    #[must_use]
    pub fn defs(&self) -> &[DefId] {
        &self.ids.defs
    }

    /// Word `k` of the outline, whose head [`Self::parts`] found.
    fn seen(&self, k: usize) -> u32 {
        word(&self.block, at::OUTLINE + 4 + 4 * k).unwrap_or(NONE)
    }

    fn def(&self, place: u32) -> Option<DefId> {
        self.ids.defs.get(place as usize).copied()
    }

    fn ty(&self, place: u32) -> Option<Ty> {
        self.ids.types.get(place as usize).copied()
    }

    fn nodes_at(&self) -> usize {
        word(&self.block, at::NODES).unwrap_or_default() as usize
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

    /// The types of its instructions and locals, each once, in order.
    #[must_use]
    pub fn values(&self) -> &[Ty] {
        self.ids
            .types
            .get(..self.seen(seen::VALUES) as usize)
            .unwrap_or(&[])
    }

    /// The type of its result.
    #[must_use]
    pub fn ret(&self) -> Option<Ty> {
        self.ty(self.seen(seen::RET))
    }

    /// Where the rows of a part of the outline are, and how many it has.
    fn part(&self, head: usize) -> (usize, usize) {
        let at = self.seen(head) as usize;
        (at + 1, self.seen(at) as usize)
    }

    /// The locals of its own parameters, the receiver first, each with its
    /// type; a closure's are its sub-body's.
    pub fn params(&self) -> impl Iterator<Item = (u32, Ty)> + '_ {
        let (at, n) = self.part(seen::PARAMS);
        let row = move |k| Some((self.seen(k), self.ty(self.seen(k + 1))?));
        (0..n).map_while(move |k| row(at + 2 * k))
    }

    /// Its operations whose `usize` type is a literal's default, each with the
    /// name of the local that it reads, if any.
    pub fn fallback(&self) -> impl Iterator<Item = (u32, Option<Symbol>)> + '_ {
        let (at, n) = self.part(seen::FALLBACK);
        (0..n).map(move |k| {
            let name = self.seen(at + 2 * k + 1);
            let name = self.ids.syms.get(name as usize).copied();
            (self.seen(at + 2 * k), name)
        })
    }

    /// What it does with the parameters that it may take by address, as
    /// `pkg.emit.taken` writes it.
    #[must_use]
    pub fn taken(&self) -> Vec<u32> {
        let (at, n) = self.part(seen::TAKEN);
        (at..at + n).map(|k| self.seen(k)).collect()
    }

    /// The sub-bodies of its generic local functions that no code of it
    /// takes at type arguments.
    pub fn unmade(&self) -> impl Iterator<Item = u32> + '_ {
        let (at, n) = self.part(seen::UNMADE);
        (at..at + n).map(|k| self.seen(k))
    }

    /// The bindings that an `Init` body gives a constant of one or two words.
    /// A module cycle's later step has none: its first gives them.
    pub fn scalars(&self) -> impl Iterator<Item = (DefId, Ty, u64)> + '_ {
        let (at, n) = self.part(seen::SCALARS);
        (0..if self.is_later_step() { 0 } else { n }).map_while(move |k| {
            let at = at + 4 * k;
            let bits = u64::from(self.seen(at + 2)) | u64::from(self.seen(at + 3)) << 32;
            Some((self.def(self.seen(at))?, self.ty(self.seen(at + 1))?, bits))
        })
    }

    /// The bindings that an `Init` body gives a constant of several words, as
    /// [`Self::scalars`] has those of one.
    pub fn constants(&self) -> impl Iterator<Item = (DefId, Ty, Vec<u32>)> + '_ {
        let (mut at, n) = self.part(seen::CONSTANTS);
        (0..if self.is_later_step() { 0 } else { n }).map_while(move |_| {
            let (def, ty) = (self.def(self.seen(at))?, self.ty(self.seen(at + 1))?);
            let words = at + 3..at + 3 + self.seen(at + 2) as usize;
            at = words.end;
            Some((def, ty, words.map(|k| self.seen(k)).collect()))
        })
    }

    /// The instruction of an `Init` body that first stores module binding `def`.
    #[must_use]
    pub fn store_of(&self, def: DefId) -> Option<usize> {
        let place = self.ids.place(def)?;
        let (at, n) = self.part(seen::GLOBALS);
        (0..n)
            .map(|k| at + 2 * k)
            .find(|&at| self.seen(at) == place)
            .map(|at| self.seen(at + 1) as usize)
    }

    fn is_later_step(&self) -> bool {
        let step = self.edits.as_ref().and_then(|e| e.step.as_ref());
        step.is_some_and(|(_, run)| run.start != 0)
    }

    /// What the closure literal of sub-body `sub` captures, each a type and
    /// whether it is a cell that the closure shares and, of those, one of its
    /// maker's frame.
    #[must_use]
    pub fn captures(&self, sub: u32) -> Option<Vec<(Ty, Capture)>> {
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
            Some((self.ty(self.seen(at + 1 + 2 * c))?, mode))
        };
        (0..self.seen(at) as usize).map(one).collect()
    }

    /// Whether the ownership passes finished it.
    #[must_use]
    pub fn elaborated(&self) -> bool {
        self.block.get(at::PHASE) == Some(&ELABORATED)
    }

    /// Whether it is one instance's body, not a generic item's own.
    #[must_use]
    pub fn instance(&self) -> bool {
        self.block.get(at::INSTANCE) == Some(&1)
    }

    /// The syntax node of each instruction.
    #[must_use]
    pub fn nodes(&self) -> Vec<NodeIdx> {
        let packed = self.block.first() == Some(&0);
        let mut r = Reader::new(self.block.get(self.nodes_at()..).unwrap_or_default());
        nodes(&mut r, packed).unwrap_or_default()
    }

    /// The syntax node of instruction `i`; none past the last.
    #[must_use]
    pub fn node(&self, i: usize) -> NodeIdx {
        if self.block.first() == Some(&0) {
            return self.nodes().get(i).copied().unwrap_or(NodeIdx::NONE);
        }
        (i < self.len())
            .then(|| word(&self.block, self.nodes_at() + 4 + 4 * i))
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

    /// The bytes with `kind` for the body's kind.
    #[must_use]
    pub fn with_kind(self, kind: BodyKind) -> Vec<u8> {
        let mut bytes = self.bytes.to_vec();
        bytes[self.block + at::KIND] = kind as u8;
        bytes
    }

    /// Each instruction's syntax node.
    #[must_use]
    pub fn nodes(&self) -> Option<Vec<NodeIdx>> {
        let at = (self.block).checked_add(word(self.bytes, self.block + at::NODES)? as usize)?;
        let packed = *self.bytes.get(self.block)? == 0;
        nodes(&mut Reader::new(self.bytes.get(at..)?), packed)
    }

    /// Each operation whose `usize` type is a literal's default, with the
    /// name of the local that it reads, if any. Cost: these, and where there
    /// are any, the symbols of the body.
    #[must_use]
    pub fn fallback(&self) -> Option<Vec<(u32, Option<String>)>> {
        let seen = |k: usize| word(self.bytes, self.block + at::OUTLINE + 4 + 4 * k);
        let at = seen(seen::FALLBACK)? as usize;
        let n = seen(at)? as usize;
        if n == 0 {
            return Some(Vec::new());
        }
        let mut r = Reader::new(self.bytes.get(HEADER..)?);
        let texts = Tables::skip(&mut r)?;
        rows(&mut r, Some)?;
        let syms = rows(&mut r, |row| texts.get(row as usize))?;
        (0..n)
            .map(|k| {
                let name = syms.get(seen(at + 2 + 2 * k)? as usize);
                Some((seen(at + 1 + 2 * k)?, name.map(|s| (**s).to_owned())))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Body, BodyKind, HEADER, Ids, PLAIN, at, seen, tir_hash, word};
    use hd_base::wire::Writer;
    use hd_base::{DefId, PathId, hash128};
    use hd_intern::{PathKind, PathTable, ShardedInterner};
    use hd_types::InternPool;

    /// A stored body of one definition, whose columns are `columns` whole
    /// words and whose syntax nodes are `nodes`.
    fn told(paths: &PathTable, columns: u32, nodes: &[u32]) -> Body {
        let path = paths.intern(PathId::NONE, PathKind::Item, "f");
        let item = DefId::from_raw(path.raw());
        let mut w = Writer::default();
        w.bytes.extend_from_slice(&[PLAIN, 0, 0, 0]);
        w.u32(0);
        w.u32(0);
        w.len_of(&[0; seen::HEAD]);
        for _ in 0..seen::HEAD {
            w.u32(0);
        }
        for c in 0..columns {
            w.u32(c % 200);
        }
        let end = u32::try_from(w.bytes.len()).expect("small");
        w.bytes[at::NODES..at::NODES + 4].copy_from_slice(&end.to_le_bytes());
        for &n in nodes {
            w.u32(n);
        }
        let block = w.bytes.into();
        let ids = Ids {
            defs: vec![item],
            ..Ids::default()
        };
        Body {
            item,
            kind: BodyKind::Fn,
            ids: ids.into(),
            block,
            edits: None,
        }
    }

    #[test]
    fn the_store_keeps_a_body_whole_in_fewer_bytes() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let tables = (&pool, &paths, &syms);
        let body = told(&paths, 1000, &[5, 6]);
        let whole = body.write(tables).expect("a wire form");
        let (wire, named) = body.stored(tables, &[]).expect("a wire form");
        assert!(wire.len() * 2 < whole.len());
        assert_eq!(named, body.paths(tables).expect("a wire form"));
        let (back, read) = Body::read(&wire, tables, &[]).expect("it reads back");
        assert_eq!(read, named);
        assert_eq!(back.write(tables).expect("a wire form"), whole);
        // Neither form's hash covers a syntax node.
        let moved = told(&paths, 1000, &[8, 9]);
        let (other, _) = moved.stored(tables, &[]).expect("a wire form");
        assert_ne!(other, wire);
        assert_eq!(tir_hash(&other), tir_hash(&wire));
        assert_ne!(tir_hash(&wire), hash128(&wire));
        assert!(word(&wire, 0).is_some_and(|end| end as usize + HEADER < wire.len()));
        for end in 0..wire.len() {
            assert!(Body::read(&wire[..end], tables, &[]).is_none(), "{end}");
        }
    }
}
