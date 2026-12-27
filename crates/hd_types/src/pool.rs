//! The types of a run (`docs/compiler/data-structures.md` §3.4, §3.9.2), as
//! the stages in hd write them: a tag and its words. What a type means is hd's
//! to know (`selfhost/src/types/pool.hd`). Here each distinct row has one
//! number, so global type equality is one integer compare, and any thread can
//! name a type to any stage. Of a row's words only the kind matters: a
//! declaration or another path, another row, or a plain number.
//!
//! A row arrives from hd's writer (`selfhost/src/types/wire.hd`), which puts
//! the keys of a requirement row and the bindings of a trait value in content
//! order, and is kept as it came: two rows of one type are the same words.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use hd_base::{AppendVec, DefId, PathId, WasmTarget};

/// A type: its row's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ty(pub u32);

/// A list of types, a row as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TyList(pub u32);

/// The tags of the rows (`selfhost/src/types/wire.hd` has the same). A number
/// that is missing here belonged to a form that is gone.
pub(crate) mod tag {
    /// `[primitive]`.
    pub(crate) const PRIM: u8 = 0;
    pub(crate) const NEVER: u8 = 1;
    pub(crate) const POISON: u8 = 2;
    /// `[declaration, index]`.
    pub(crate) const PARAM: u8 = 6;
    /// `[parameters, result, row, form, lifetimes...]`.
    pub(crate) const FN: u8 = 8;
    /// `[type...]`.
    pub(crate) const LIST: u8 = 9;
    /// `[trait, arguments, (declaration, type)...]`.
    pub(crate) const TRAIT_VALUE: u8 = 12;
    /// `[declaration, trait, self type, arguments]`.
    pub(crate) const ASSOC: u8 = 13;
    /// `[n, n keys..., (declaration, index)...]`.
    pub(crate) const ROW: u8 = 14;
    /// `[row]`.
    pub(crate) const ROW_TY: u8 = 15;
    /// `[row]`.
    pub(crate) const CONTEXT: u8 = 16;
    /// `[type]`, as the next three.
    pub(crate) const REF: u8 = 21;
    pub(crate) const REF_MUT: u8 = 22;
    /// `[declaration, site, arguments, bound, whether it borrows]`.
    pub(crate) const OPAQUE: u8 = 23;
    pub(crate) const CREF: u8 = 24;
    pub(crate) const CREF_MUT: u8 = 25;
    /// `[primitive, low half, high half]`; a string's value is a path.
    pub(crate) const CONST: u8 = 26;
    /// `[shape, declaration, arguments]`: 0 is a declared type, and of the
    /// others, which have no declaration, 2 is a tuple.
    pub(crate) const ADT: u8 = 28;
    /// A type by its content hash, in a fingerprint only
    /// ([`crate::wire::TableWriter::hashing`]).
    pub(crate) const HASHED: u8 = 29;
    /// `[declaration, number, arguments, signature, captures, writes]`.
    pub(crate) const CLOSURE: u8 = 30;
    /// `[index]`: a type argument that no source type spells.
    pub(crate) const MARKER: u8 = 31;
    /// A type that the reader has, by its position in the list both sides
    /// hold ([`crate::wire::Told`]).
    pub(crate) const KNOWN: u8 = 32;
}

/// The number of `string` among the primitives.
const STRING: u32 = 13;

/// What a word of a row names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Plain,
    Path,
    /// A type, a list or a requirement row.
    Row,
}

/// What word `i` of a row with these words names.
pub(crate) fn kind(tag: u8, words: &[Ty], i: usize) -> Word {
    use Word::{Path, Plain, Row};

    let first = words.first().map_or(0, |w| w.0);
    let pick = |kinds: &[Word]| kinds.get(i).copied().unwrap_or(Word::Plain);
    match tag {
        tag::LIST
        | tag::ROW_TY
        | tag::CONTEXT
        | tag::REF
        | tag::REF_MUT
        | tag::CREF
        | tag::CREF_MUT => Row,
        tag::ADT if first == 0 => pick(&[Plain, Path, Row]),
        tag::ADT => pick(&[Plain, Plain, Row]),
        tag::PARAM => pick(&[Path]),
        tag::FN => pick(&[Row, Row, Row]),
        tag::TRAIT_VALUE if i == 0 || i > 1 && i.is_multiple_of(2) => Path,
        tag::TRAIT_VALUE => Row,
        tag::ASSOC => pick(&[Path, Path, Row, Row]),
        tag::OPAQUE => pick(&[Path, Plain, Row, Row]),
        tag::CLOSURE => pick(&[Path, Plain, Row, Row, Row]),
        tag::CONST if first == STRING => pick(&[Plain, Path]),
        tag::ROW if i == 0 => Plain,
        tag::ROW if i <= first as usize => Row,
        tag::ROW if (i - first as usize) % 2 == 1 => Path,
        _ => Plain,
    }
}

/// Whether a stored row can have this tag and so many words.
pub(crate) fn well_formed(tag: u8, words: &[Ty]) -> bool {
    let len = words.len();
    match tag {
        tag::NEVER | tag::POISON => len == 0,
        tag::PRIM | tag::MARKER | tag::ROW_TY | tag::CONTEXT => len == 1,
        tag::REF | tag::REF_MUT | tag::CREF | tag::CREF_MUT => len == 1,
        tag::PARAM => len == 2,
        tag::ADT | tag::CONST => len == 3,
        tag::ASSOC => len == 4,
        tag::OPAQUE => len == 5,
        tag::CLOSURE => len == 6,
        tag::FN => len >= 4,
        tag::TRAIT_VALUE => len >= 2 && len.is_multiple_of(2),
        tag::ROW => {
            let keys = words.first().map_or(usize::MAX, |n| n.0 as usize);
            keys < len && (len - 1 - keys).is_multiple_of(2)
        }
        tag::LIST => true,
        _ => false,
    }
}

/// Set in a row's tag when the row holds a type parameter at any depth.
const OPEN: u8 = 0x80;

/// The rows, append-only: a row's words are a run of `words`. A word that is
/// no type is wrapped like one, so that a list is lent where it lies.
#[derive(Default)]
struct Rows {
    tag: AppendVec<u8>,
    start: AppendVec<u32>,
    len: AppendVec<u32>,
    words: AppendVec<Ty>,
}

impl Rows {
    fn tag(&self, id: u32) -> u8 {
        self.tag[id] & !OPEN
    }

    fn words(&self, id: u32) -> &[Ty] {
        self.words.run(self.start[id], self.len[id])
    }

    fn is(&self, id: u32, tag: u8, words: &[Ty]) -> bool {
        self.tag(id) == tag && self.words(id) == words
    }

    /// Appends one row. The caller serializes appends, so the columns stay
    /// aligned.
    fn push(&self, tag: u8, words: &[Ty]) -> u32 {
        let named = |i: usize| kind(tag, words, i);
        let open = tag == tag::PARAM
            || (words.iter().enumerate()).any(|(i, w)| match named(i) {
                Word::Row => self.tag[w.0] & OPEN != 0,
                Word::Path => tag == tag::ROW,
                Word::Plain => false,
            });
        let len = crate::word(words.len());
        let start = self.words.push_run(len, Ty::NEVER, words.iter().copied());
        let id = self.tag.push(tag | if open { OPEN } else { 0 });
        self.start.push(start);
        self.len.push(len);
        id
    }
}

/// A 64-bit hash of a row (Fx-style word mixing with a final fold). It picks
/// shards and probe slots only; nothing hashed or printed reads it.
fn hash(tag: u8, words: &[Ty]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mix = |h: u64, w: u32| (h.rotate_left(5) ^ u64::from(w)).wrapping_mul(K);
    let mut h = words.iter().map(|w| w.0).fold(mix(0, tag.into()), mix);
    h ^= h >> 29;
    h = h.wrapping_mul(K);
    h ^ (h >> 32)
}

/// A slot word's hash and id.
fn split(w: u64) -> (u32, u32) {
    (low(w >> 32), low(w) - 1)
}

/// The low 32 bits of `w`.
fn low(w: u64) -> u32 {
    let [a, b, c, d, ..] = w.to_le_bytes();
    u32::from_le_bytes([a, b, c, d])
}

/// A hash-to-index table (§3.9.4: hash maps are only indexes): open
/// addressing over `(hash, id)` words. Content lives in the columns; a
/// probe compares the stored hash, then the row.
#[derive(Default)]
struct IdTable {
    /// `hash << 32 | (id + 1)`; 0 is an empty slot.
    slots: Vec<u64>,
    len: usize,
}

impl IdTable {
    fn find(&self, hash: u32, eq: impl Fn(u32) -> bool) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut s = hash as usize & mask;
        loop {
            let w = self.slots[s];
            if w == 0 {
                return None;
            }
            let (h, id) = split(w);
            if h == hash && eq(id) {
                return Some(id);
            }
            s = (s + 1) & mask;
        }
    }

    /// Inserts an id whose content `find` just missed.
    fn insert(&mut self, hash: u32, id: u32) {
        if (self.len + 1) * 4 > self.slots.len() * 3 {
            let old = std::mem::take(&mut self.slots);
            self.slots = vec![0; (old.len() * 2).max(64)];
            for w in old.into_iter().filter(|w| *w != 0) {
                self.place(w);
            }
        }
        self.place(u64::from(hash) << 32 | (u64::from(id) + 1));
        self.len += 1;
    }

    fn place(&mut self, w: u64) {
        let mask = self.slots.len() - 1;
        let mut s = split(w).0 as usize & mask;
        while self.slots[s] != 0 {
            s = (s + 1) & mask;
        }
        self.slots[s] = w;
    }
}

/// Dedup shards, selected by the content hash's top bits (§3.3).
const SHARDS: usize = 64;
/// Slots of each thread's read-through table (§3.3 item 6).
const READ_THROUGH_SLOTS: usize = 4096;

/// One shard on its own cache lines, so two shards' locks never share one.
#[repr(align(128))]
#[derive(Default)]
struct Shard(Mutex<IdTable>);

/// Numbers pools, so a thread's read-through table knows whose ids it holds.
static NEXT_POOL: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// This thread's read-through table (§3.3 item 6): the pool it serves
    /// and direct-mapped `hash << 32 | (id + 1)` slots. A row never changes,
    /// so a slot is never stale; a hit is still checked against the row,
    /// because slots are shared by hashes.
    static READ_THROUGH: RefCell<(u64, Vec<u64>)> = const { RefCell::new((0, Vec::new())) };
}

/// The rows of a run. Dedup goes through a thread's read-through table, then
/// one of 64 locked shards; a miss appends under one append lock.
pub struct InternPool {
    rows: Rows,
    append: Mutex<()>,
    shards: Box<[Shard]>,
    uid: u64,
    /// The build's Wasm target: the width of `usize` and of an address
    /// (`types.usize.targets`), as rustc's `TyCtxt::data_layout`.
    target: WasmTarget,
}

impl Ty {
    pub const I32: Ty = Ty(2);
    pub const USIZE: Ty = Ty(8);
    pub const BOOL: Ty = Ty(11);
    pub const STRING: Ty = Ty(STRING);
    pub const NEVER: Ty = Ty(14);
    /// `void`, the empty tuple type `()` (`types.void`).
    pub const VOID: Ty = Ty(18);
}

impl TyList {
    pub const EMPTY: TyList = TyList(16);
}

impl Default for InternPool {
    fn default() -> Self {
        let pool = Self {
            rows: Rows::default(),
            append: Mutex::new(()),
            shards: (0..SHARDS).map(|_| Shard::default()).collect(),
            uid: NEXT_POOL.fetch_add(1, Ordering::Relaxed),
            target: WasmTarget::Wasm32,
        };
        // First (§3.3 item 5), so that `Ty::I32` and the others are constants.
        for primitive in 0..Ty::NEVER.0 {
            pool.intern(tag::PRIM, &[Ty(primitive)]);
        }
        pool.intern(tag::NEVER, &[]);
        pool.intern(tag::POISON, &[]);
        pool.list(&[]);
        pool.intern(tag::ROW, &[Ty(0)]);
        pool.tuple(&[]);
        pool
    }
}

impl InternPool {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A pool for a build of `target`.
    #[must_use]
    pub fn for_target(target: WasmTarget) -> Self {
        Self {
            target,
            ..Self::default()
        }
    }

    /// The build's Wasm target.
    #[must_use]
    pub fn target(&self) -> WasmTarget {
        self.target
    }

    /// The bits of a `usize` on the build's target: 32 or 64.
    #[must_use]
    pub fn usize_bits(&self) -> u8 {
        self.target.ptr_bits()
    }

    /// The number of a row. A hit allocates nothing: the words are hashed and
    /// compared where they lie.
    pub(crate) fn intern(&self, tag: u8, words: &[Ty]) -> u32 {
        let h = hash(tag, words);
        let h32 = low(h);
        let slot = h32 as usize % READ_THROUGH_SLOTS;
        let same = |id| self.rows.is(id, tag, words);
        let cached = READ_THROUGH.with(|rt| {
            let rt = rt.borrow();
            let w = if rt.0 == self.uid { rt.1[slot] } else { 0 };
            if w == 0 {
                return None;
            }
            let (sh, id) = split(w);
            (sh == h32 && same(id)).then_some(id)
        });
        if let Some(id) = cached {
            return id;
        }
        // The hash's top six bits pick one of the 64 shards.
        let shard = &self.shards[usize::from(h.to_be_bytes()[0] >> 2)].0;
        let mut index = shard.lock().unwrap_or_else(PoisonError::into_inner);
        let id = index.find(h32, same).unwrap_or_else(|| {
            // A miss: append, publish, then index (§3.3 item 2).
            let id = {
                let _held = self.append.lock().unwrap_or_else(PoisonError::into_inner);
                self.rows.push(tag, words)
            };
            index.insert(h32, id);
            id
        });
        drop(index);
        READ_THROUGH.with(|rt| {
            let mut rt = rt.borrow_mut();
            if rt.0 != self.uid {
                rt.0 = self.uid;
                rt.1.clear();
                rt.1.resize(READ_THROUGH_SLOTS, 0);
            }
            rt.1[slot] = u64::from(h32) << 32 | (u64::from(id) + 1);
        });
        id
    }

    /// The tag and the words of a row.
    pub(crate) fn row(&self, id: u32) -> (u8, &[Ty]) {
        (self.rows.tag(id), self.rows.words(id))
    }

    pub fn list(&self, types: &[Ty]) -> TyList {
        TyList(self.intern(tag::LIST, types))
    }

    /// A list's items, borrowed from the pool: no copy.
    #[must_use]
    pub fn list_items(&self, l: TyList) -> &[Ty] {
        match self.row(l.0) {
            (tag::LIST, items) => items,
            _ => &[],
        }
    }

    /// The tuple of these types.
    pub fn tuple(&self, items: &[Ty]) -> Ty {
        let none = PathId::NONE.raw();
        Ty(self.intern(tag::ADT, &[Ty(2), Ty(none), Ty(self.list(items).0)]))
    }

    /// The declared type `def` with no arguments.
    pub fn declared(&self, def: DefId) -> Ty {
        Ty(self.intern(tag::ADT, &[Ty(0), Ty(def.raw()), Ty(TyList::EMPTY.0)]))
    }

    /// `&mut inner`, or `*mut inner` when it is counted.
    pub fn exclusive(&self, inner: Ty, counted: bool) -> Ty {
        let tag = if counted { tag::CREF_MUT } else { tag::REF_MUT };
        Ty(self.intern(tag, &[inner]))
    }

    /// The declaration that `t`, a closure's type, is in, its number there and
    /// its type arguments; `None` for another type.
    #[must_use]
    pub fn closure(&self, t: Ty) -> Option<(DefId, u32, TyList)> {
        match self.row(t.0) {
            (tag::CLOSURE, [item, number, args, ..]) => {
                Some((DefId::from_raw(item.0), number.0, TyList(args.0)))
            }
            _ => None,
        }
    }

    /// Whether `t` holds a type parameter.
    #[must_use]
    pub fn has_param(&self, t: Ty) -> bool {
        self.rows.tag[t.0] & OPEN != 0
    }

    /// Appends the declarations that `t` names itself to `defs`, and the types
    /// that it is made of to `types`: a list's items and a requirement row's
    /// keys in the place of either. cost: one pass over them.
    pub fn parts(&self, t: Ty, defs: &mut Vec<DefId>, types: &mut Vec<Ty>) {
        let (tag, words) = self.row(t.0);
        for (i, word) in words.iter().enumerate() {
            match kind(tag, words, i) {
                // A parameter is no declaration, and neither is a text.
                Word::Path if tag != tag::PARAM && tag != tag::CONST => {
                    defs.push(DefId::from_raw(word.0));
                }
                Word::Path | Word::Plain => {}
                Word::Row => match self.row(word.0) {
                    (tag::LIST, items) => types.extend_from_slice(items),
                    (tag::ROW, words) => {
                        let keys = words[0].0 as usize;
                        types.extend_from_slice(&words[1..=keys]);
                    }
                    _ => types.push(*word),
                },
            }
        }
    }

    /// Rows in this pool, as the run's metrics report them.
    #[must_use]
    pub fn item_count(&self) -> u32 {
        self.rows.tag.len()
    }
}
