//! Host codecs over linear memory (`crates/hd_wasm/DESIGN.md` §23.23):
//! the encoders and decoders of the values that cross the exchange buffer
//! (`crates/hd_run_wasmtime/DESIGN.md` §17.4), generated per boundary type
//! from its linear layout, and the host method slots that call them.
//!
//! The boundary bytes follow the host ABI: an encoder reads a value from its Wasm values (and, for a list, from
//! its buffer in the heap) and writes it to the exchange buffer; a decoder
//! reads the exchange buffer and builds the value's Wasm values, allocating its strings and
//! lists in the heap with their counts. Strings and byte lists cross with
//! one `memory.copy` between the two memories.
//!
//! Each encoder is `(off, values...) -> off'`: it writes the value at
//! `off`, growing the buffer first, and returns the end. Each decoder is
//! `(off) -> (values..., off')`: it reads the value at `off`, checking
//! every length against the buffer's size, and returns its values, each
//! with a count of its own, and the end. A malformed or out-of-range
//! result is the `host-contract` panic.

use crate::op::Op as I;
use hd_base::{DefId, Hash128, StageResult};
use hd_mono::layout::StdKind;
use hd_mono::{BoundaryMap, ProgramEnv, subst};
use hd_types::AdtId;
use hd_types::{InternPool, Prim, Ty, TyData, TyList};
use wasm_encoder::BlockType;

use crate::Input;
use crate::layout::{self, IsOps as _, Leaf};
use crate::module::{BUF, EMPTY, Func, HEAP, Import, Ins, Module, Sym, Val, mem};
use crate::rt::{Elem, Helper, LIST_ELEMS, LIST_LEN, own_arg};
use crate::task::{HostArg, HostRes};

/// A boundary type on this backend: its structure, and what its codecs
/// need of its linear layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LTy {
    /// `void`: no bytes, no values.
    Void,
    /// An integer or `bool` (one bit): LEB128, zigzag
    /// when signed; an `i64` past 32 bits, else an `i32`.
    Int {
        bits: u8,
        signed: bool,
    },
    /// A Unicode scalar value: unsigned LEB128, checked before narrowing.
    Char,
    /// Raw IEEE 754 little-endian bytes.
    F32,
    F64,
    /// A string `(address, length)`: its length, then its bytes.
    Str,
    /// `List[u8]`, a buffer's address: its length, then its bytes.
    Bytes,
    /// Any other list: its count, then its elements.
    List(Box<LList>),
    /// A struct or a tuple, inline: its fields in order, whose values
    /// follow one another.
    Record(Vec<LTy>),
    /// An enum or an optional: the variant index, then the payload fields.
    Enum(Box<LEnum>),
    /// A host handle: its number. It only crosses from the host.
    Handle(Box<LHandle>),
    /// A data type with a field that is not `pub`, at a runtime profile's
    /// boundary: the string its std host codec writes or reads
    /// (`module.boundary.serialize.exact`).
    Codec(Box<LCodec>),
    /// A recursive data type: its one encoder and one decoder, which call
    /// themselves where the type recurs ([`Named`]).
    Named(Box<LNamed>),
    /// `Map[K, V]`, a table's address: its live entry count, then each
    /// entry's key and value in the order they were added
    /// (`module.boundary.allowed`).
    Map(Box<LMap>),
    /// A host method's `never` result (`module.boundary.never-result`): no
    /// bytes and no values. Its decoder is the `host-contract` panic that
    /// names the method `label`, for a host that answers anyway.
    Never(Box<str>),
    /// A counted reference `*T` or `*mut T` to data, the object's
    /// address: its referent's tree (`module.boundary.tree`).
    Object(Box<LObject>),
    /// A sequence that crosses through its traits
    /// (`module.boundary.sequence`): as `List`, its count, then its
    /// elements, or its bytes for `u8` elements.
    Seq(Box<LSeq>),
    /// A map that crosses through its traits
    /// (`module.boundary.map-traits`): as `Map`, its entry count, then each
    /// entry's key and value in its cursor's order.
    Table(Box<LTable>),
}

/// A collection a codec lends to std as `&C`: its Wasm values, and the
/// layout it stores them in, in a frame on the local stack.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LHeld {
    pub vals: Vec<Val>,
    pub size: u32,
    pub leaves: Vec<Leaf>,
}

/// A sequence at the boundary (`hd_mono::SeqCodec`). Its encoder reads
/// `span_len()` elements from `span_base()`; its decoder decodes the
/// elements into a scratch room, makes it a run, and moves the run into a
/// new collection with one `literal_extend_run`. No element crosses
/// through a call of its own, and a byte span crosses in one copy.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LSeq {
    pub held: LHeld,
    /// The element's layout in the span: `size_of[T]()` bytes each.
    pub size: u32,
    pub leaves: Vec<Leaf>,
    /// The element's boundary type; `None` for `u8`, whose bytes copy at
    /// once.
    pub ty: Option<LTy>,
    /// Out of hd: `span_base` and `span_len`.
    pub span: Option<[Hash128; 2]>,
    /// Into hd.
    pub build: Option<Box<LBuild>>,
}

/// How a sequence's decoder builds the collection.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LBuild {
    /// `room`, `run_of_room[T]`, `literal_with_capacity` and
    /// `literal_extend_run`.
    pub calls: [Hash128; 4],
    /// The run's Wasm values.
    pub run: Vec<Val>,
    /// How the run counts when `literal_extend_run` only borrows it: the
    /// decoder then drops it after the call.
    pub left: crate::rt::Counted,
}

/// A map at the boundary (`hd_mono::TableCodec`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LTable {
    pub held: LHeld,
    pub key: LTy,
    pub val: LTy,
    /// Out of hd.
    pub walk: Option<Box<LWalk>>,
    /// Into hd.
    pub build: Option<Box<LFill>>,
}

/// How a map's encoder walks the cursor of `&C` (`Iterable[(K, &V)]`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LWalk {
    /// The cursor, which `next` takes as `&mut`.
    pub cursor: LHeld,
    /// `iter`, `len` and `next`.
    pub calls: [Hash128; 3],
    /// The layout of `next`'s result `(K, &V)?`, and the index of `.Some`.
    pub next: Box<layout::Flat>,
    pub some: u32,
    /// How many Wasm values a key has.
    pub key_vals: u32,
    /// The value's layout behind the yielded reference.
    pub val_leaves: Vec<Leaf>,
    /// How a yielded key and the spent cursor count: each is released.
    pub key_counted: crate::rt::Counted,
    pub cursor_counted: crate::rt::Counted,
}

/// How a map's decoder builds the collection.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LFill {
    /// `literal_with_capacity` and `literal_insert`.
    pub calls: [Hash128; 2],
    /// How a key and a value count when `literal_insert` only borrows
    /// them: the decoder then releases them after the call.
    pub left: [crate::rt::Counted; 2],
}

/// A counted reference at the boundary. It crosses as its referent, with
/// no trace of the reference, as std's `Serialize for *T` writes it
/// (`std-serde.std.counted-reference`). The decoder puts each referent in
/// a new object (`ref.box.new`), so a node that an acyclic graph shares
/// arrives once per path, as that many objects (`module.boundary.sharing`).
///
/// The encoder marks an object on its path in the object's count word
/// ([`ON_PATH`]), as a tracing collector marks a header during its walk,
/// so a value that reaches itself again is the `boundary-cycle` failure
/// (`module.boundary.cycle`) at O(1) per object, with no set to allocate.
/// Only an object that can be on a cycle (`cycle::holding`) is marked.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LObject {
    /// The referent's layout in the object and the object's release
    /// glue: its counted references, and whether it takes part in cycle
    /// collection. No std type with a `Drop` hook crosses into hd (none
    /// implements `Deserialize`, `module.boundary.error`), so it has no
    /// drop calls.
    pub elem: Elem,
    /// Whether its release glue can reach another object with the same
    /// glue (`cycle::recursive_object`), which then drains iteratively.
    pub recursive: bool,
    /// Whether an object of the type can be on a cycle, so the encoder
    /// marks it on its path.
    pub tracked: bool,
    pub ty: LTy,
}

/// The count-word bit the encoder sets on an object while the object is
/// on its path ([`LObject`]). A count stays below it, as 2^30 references
/// would fill all of wasm32's memory. Every `*T` object is a heap one from
/// `rt:new` (`box`, `ref.expr.allocate`, or a decoder), counted from 1: a
/// static object, whose count word is 0, is a list buffer, a string, a
/// once-cell or a top-level binding's slot, and `ref.box.object` lets no
/// counted reference refer to one. Between the mark and the unmark only the
/// referent's encoders run; they read the value and write the buffer, and
/// a codec's retain of its argument is released by the codec, so any count
/// taken in between is given back around the bit.
const ON_PATH: u32 = 1 << 30;

/// A map at the boundary: its entry as the map glue lays it out, the key
/// operations its decoder rebuilds the table with
/// (`module.boundary.map-decode`), and its key and value types.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LMap {
    pub entry: crate::map::Entry,
    pub ops: crate::map::KeyOps,
    pub key: LTy,
    pub val: LTy,
}

/// A recursive data type's codec pair by number, in [`Named`], and its
/// Wasm values. Every occurrence of the type, the recursive ones inside
/// its own definition included, is this one node, so the type has one
/// encoder and one decoder.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LNamed {
    pub id: usize,
    pub vals: Vec<Val>,
}

/// The module's recursive boundary types (#1550): each one's definition,
/// in which the type's own occurrences are [`LTy::Named`], by number, and
/// the number of each type at each boundary direction.
///
/// [`of`] finds a recursive type as a nominal type it reaches again on its
/// path, as rustc's trait solver finds a cycle on its evaluation stack.
/// Only such a type is named; any other stays inline, so a program with
/// no recursive boundary type emits the codecs it did before.
#[derive(Default)]
pub struct Named {
    defs: Vec<Option<LTy>>,
    at: hd_base::HashMap<(Ty, Option<(bool, bool)>), usize>,
}

impl Named {
    /// Type `id`'s definition.
    fn def(&self, id: usize) -> &LTy {
        // ruled out: `data_of` fills a definition before it returns any
        // type that names it; a failed fill fails the link first.
        self.defs[id]
            .as_ref()
            .expect("ruled out: a named boundary type is defined before its codec is built")
    }
}

/// A list's element: its layout in the buffer and its boundary type.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LList {
    pub elem: Elem,
    pub ty: LTy,
}

/// An enum's layout (`layout::Flat`: its cells, its tag, each payload
/// field's leaves among the cells) and, per variant, each payload field's
/// boundary type. The host format is the variant index, then the fields.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LEnum {
    pub layout: Box<layout::Flat>,
    pub variants: Vec<Vec<LTy>>,
}

/// A host handle's trait value: a box holding the handle number, beside
/// the static vtable `vtable` of host calls that take the number first,
/// and `wrap`, the `std.rt.host_provider` instance that puts it behind
/// a trait value reference (`std-net.handles.ref`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LHandle {
    pub vtable: usize,
    pub wrap: Hash128,
    /// Package handles release the JS registry record on the last HD count.
    /// This drops a binding, without invoking a provider's resource methods.
    pub release: Option<String>,
}

/// A private-field data type's host codec: the std instance that makes
/// its string (`&T -> string`) when the value leaves hd, or builds it from
/// the string (`string -> T`) when it enters.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LCodec {
    pub vals: Vec<Val>,
    /// A synchronous outbound codec receives a local reference to these
    /// bytes, so serialization neither copies nor drops the source value.
    pub size: u32,
    pub leaves: Vec<Leaf>,
    pub codec: Hash128,
}

impl LTy {
    /// Flattened signature width, without allocating values or descending
    /// through recursive codecs. Record nesting uses an explicit worklist.
    #[must_use]
    pub fn value_count(&self) -> usize {
        self.value_count_with(&mut || {})
    }

    pub fn value_count_with(&self, visit: &mut impl FnMut()) -> usize {
        let mut work = vec![self];
        let mut count = 0;
        while let Some(ty) = work.pop() {
            visit();
            count += match ty {
                LTy::Void | LTy::Never(_) => 0,
                LTy::Int { .. }
                | LTy::Char
                | LTy::F32
                | LTy::F64
                | LTy::Bytes
                | LTy::List(_)
                | LTy::Map(_)
                | LTy::Object(_) => 1,
                LTy::Str | LTy::Handle(_) => 2,
                LTy::Seq(q) => q.held.vals.len(),
                LTy::Table(t) => t.held.vals.len(),
                LTy::Record(fields) => {
                    work.extend(fields);
                    0
                }
                LTy::Enum(enumeration) => enumeration.layout.mem.leaves.len(),
                LTy::Codec(codec) => codec.vals.len(),
                LTy::Named(named) => named.vals.len(),
            };
        }
        count
    }

    /// The type's Wasm values (`layout::vals`).
    #[must_use]
    pub fn vals(&self) -> Vec<Val> {
        match self {
            LTy::Void | LTy::Never(_) => vec![],
            LTy::Int { bits, .. } => vec![if *bits > 32 { Val::I64 } else { Val::I32 }],
            LTy::Char => vec![Val::I32],
            LTy::F32 => vec![Val::F32],
            LTy::F64 => vec![Val::F64],
            LTy::Str | LTy::Handle(_) => vec![Val::I32, Val::I32],
            LTy::Bytes | LTy::List(_) | LTy::Map(_) | LTy::Object(_) => vec![Val::I32],
            LTy::Record(fields) => fields.iter().flat_map(LTy::vals).collect(),
            LTy::Enum(e) => e.layout.mem.vals(),
            LTy::Codec(c) => c.vals.clone(),
            LTy::Named(n) => n.vals.clone(),
            LTy::Seq(q) => q.held.vals.clone(),
            LTy::Table(t) => t.held.vals.clone(),
        }
    }

    /// Whether the value has no bytes on the wire and no Wasm values:
    /// `void`, or a record of such fields, as a struct with no fields.
    /// Its codecs do nothing, so a caller emits no call to them.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            LTy::Void => true,
            LTy::Record(fields) => fields.iter().all(LTy::is_empty),
            _ => false,
        }
    }

    /// Whether a host handle is in the value: it only crosses from the
    /// host. Each named type's definition is visited once. Only a debug
    /// build's check of `module.boundary.not-safe.error` asks it.
    #[cfg(debug_assertions)]
    #[must_use]
    pub fn holds_handle(&self, named: &Named) -> bool {
        let mut seen = hd_base::HashSet::default();
        let mut work = vec![self];
        while let Some(t) = work.pop() {
            match t {
                LTy::Handle(_) => return true,
                LTy::List(l) => work.push(&l.ty),
                LTy::Map(mp) => work.extend([&mp.key, &mp.val]),
                LTy::Seq(q) => work.extend(&q.ty),
                LTy::Table(t) => work.extend([&t.key, &t.val]),
                LTy::Object(o) => work.push(&o.ty),
                LTy::Record(fields) => work.extend(fields),
                LTy::Enum(e) => work.extend(e.variants.iter().flatten()),
                LTy::Named(n) => {
                    if seen.insert(n.id) {
                        work.push(named.def(n.id));
                    }
                }
                LTy::Void
                | LTy::Never(_)
                | LTy::Int { .. }
                | LTy::Char
                | LTy::F32
                | LTy::F64
                | LTy::Str
                | LTy::Bytes
                | LTy::Codec(_) => {}
            }
        }
        false
    }

    /// An enum whose payloads are at most one payload-free enum each. Its
    /// encoding is one or two variant indices, which a host leaf reads as
    /// bytes (`HostRes::Tags`).
    #[must_use]
    pub fn is_tags(&self) -> bool {
        let LTy::Enum(e) = self else {
            return false;
        };
        e.variants.len() < 128
            && e.layout
                .cell()
                .is_some_and(|d| d.enc == layout::Enc::Direct)
            && e.variants.iter().all(|v| match v.as_slice() {
                [] | [LTy::Void] => true,
                [LTy::Enum(p)] => p.variants.len() < 128 && p.variants.iter().all(Vec::is_empty),
                _ => false,
            })
    }
}

/// A runtime profile's boundary: the host codecs its private-field types
/// cross through, and whether the value leaves hd.
#[derive(Clone, Copy)]
pub struct AtProfile<'a> {
    pub codecs: &'a BoundaryMap,
    pub out: bool,
    /// Package adapters use nominal namespaces, including returned handles.
    pub package: bool,
    /// The concrete owner arguments of an inherited method, Self first.
    pub arguments: Option<TyList>,
}

/// The boundary type of `t`, a type in a checked host signature
/// (`module.boundary.not-safe.error` rejects one that cannot cross).
pub fn of(input: &Input<'_>, m: &mut Module, t: Ty, at: Option<AtProfile<'_>>) -> StageResult<LTy> {
    of_at(input, m, t, &mut Vec::new(), at)
}

/// The nominal data types `of_at` is building, outermost first, each with
/// its [`Named`] number once one of its parts reaches it again.
type Path = Vec<(Ty, Option<usize>)>;

/// The nominal data types [`package_value`] is building, outermost first,
/// each with its schema binder number once one of its parts reaches it
/// again.
type Binders = Vec<(Ty, Option<u32>)>;

fn of_at(
    input: &Input<'_>,
    m: &mut Module,
    t: Ty,
    path: &mut Path,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    let (pool, env) = (input.pool, input.env);
    let s = layout::strip_newtype(pool, env, t);
    // A sequence or a map crosses through its traits, before a private
    // field would send it through its std host codec.
    let collected = &input.collected.boundary;
    if let Some(c) = collected.get(&t).or_else(|| collected.get(&s)) {
        if let Some(seq) = &c.seq {
            return seq_of(input, m, s, seq, path, at);
        }
        if let Some(table) = &c.table {
            return table_of(input, m, s, table, path, at);
        }
    }
    // A data type with a field that is not `pub` crosses a profile's
    // boundary as the string of its std host codec.
    if let (TyData::Adt(AdtId::Declared(def), _), Some(at)) = (pool.get(s), at)
        && env.has_private_field(def)
    {
        return codec(input, t, s, at);
    }
    let int = |bits, signed| LTy::Int { bits, signed };
    Ok(match pool.get(s) {
        TyData::Prim(p) => match p {
            Prim::F32 => LTy::F32,
            Prim::F64 => LTy::F64,
            Prim::I8 => int(8, true),
            Prim::I16 => int(16, true),
            Prim::I32 => int(32, true),
            Prim::I64 => int(64, true),
            Prim::U8 => int(8, false),
            Prim::U16 => int(16, false),
            Prim::U32 | Prim::Usize => int(32, false),
            Prim::U64 => int(64, false),
            Prim::Bool => int(1, false),
            Prim::Char => LTy::Char,
            Prim::String => LTy::Str,
        },
        // A rest element is one more member, its `List[T]`
        // (`types.tuple.rest.list`).
        TyData::Adt(AdtId::Product { .. }, _) => {
            let mut fields = Vec::new();
            for e in layout::tuple_members(pool, s) {
                fields.push(of_at(input, m, e, path, at)?);
            }
            // `void` is the empty tuple (`types.void`): it crosses as no
            // value.
            if fields.is_empty() {
                LTy::Void
            } else {
                LTy::Record(fields)
            }
        }
        TyData::Ref { inner, counted, .. } => {
            let referent = layout::strip_newtype(pool, env, inner);
            let TyData::TraitValue { def, args, .. } = pool.get(referent) else {
                // ruled out: module.boundary.not-safe.error (hd_check
                // header::crossing_fault) rejects a local reference to data.
                debug_assert!(counted, "a local reference to data at the host boundary");
                return object_of(input, m, inner, path, at);
            };
            // A trait value reference to a host handle: the handle,
            // behind the reference the `host_provider` instance makes.
            // ruled out: hd_mono's note_boundary_value records that
            // wrapper for each trait value reference a host result brings
            // in, and module.boundary.not-safe.error (hd_check
            // header::crossing_fault) rejects one passed to the host.
            let Some(wrap) = input.collected.boundary.get(&t).and_then(|c| c.handle_ref) else {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a host handle without its `host_provider` wrapper",
                ));
            };
            // ruled out: module.host.package.not-generic (hd_check
            // header::boundary) rejects a returned handle trait with type
            // parameters, and std's handle traits declare none.
            debug_assert_eq!(args, TyList::EMPTY, "a generic host handle trait");
            LTy::Handle(Box::new(handle_of(input, m, def, at, wrap)?))
        }
        TyData::Adt(AdtId::Sum, args) => {
            let variants: Vec<Vec<Ty>> = pool.list_items(args).iter().map(|&t| vec![t]).collect();
            return enum_of(input, m, &variants, path, at);
        }
        TyData::Adt(AdtId::Declared(def), args) => match env.std_kind(def) {
            hd_mono::layout::StdKind::List => {
                let items = pool.list_items(args);
                debug_assert_eq!(items.len(), 1, "ruled out: `List` has one element type");
                let e = items[0];
                // ruled out: std's `List` comes with `std.rt`, whose
                // runtime items hd_driver roots whenever std has their
                // bodies, so a program with a list links the allocator.

                if matches!(
                    pool.get(layout::strip_newtype(pool, env, e)),
                    TyData::Prim(Prim::U8)
                ) {
                    LTy::Bytes
                } else {
                    let mem = layout::mem(pool, env, e)?;
                    let counted = crate::rt::counted_of(input, m, e)?;
                    let elem = Elem {
                        size: mem.size,
                        leaves: mem.leaves,
                        counted,
                        parts: Vec::new(),
                        cyclic: crate::cycle::object(pool, env, t),
                        leaf: crate::rt::leaf_object(input, e)?,
                    };
                    let ty = of_at(input, m, e, path, at)?;
                    LTy::List(Box::new(LList { elem, ty }))
                }
            }
            hd_mono::layout::StdKind::Map => {
                let items = pool.list_items(args);
                debug_assert_eq!(
                    items.len(),
                    2,
                    "ruled out: `Map` has a key and a value type"
                );
                let (k, v) = (items[0], items[1]);
                let entry = crate::map::Entry::of(input, m, s, (k, v))?;
                let collected = &input.collected.boundary;
                // ruled out: hd_mono's note_boundary_value selects the key
                // operations of every map type a boundary value reaches.
                let ops = (collected.get(&t).or_else(|| collected.get(&s)))
                    .and_then(|c| c.map_key.as_ref())
                    .map(|o| crate::map::KeyOps::of(input, m, o, &entry.key_vals()))
                    .transpose()?
                    .expect("ruled out: a boundary map without its key operations");
                let key = of_at(input, m, k, path, at)?;
                let val = of_at(input, m, v, path, at)?;
                LTy::Map(Box::new(LMap {
                    entry,
                    ops,
                    key,
                    val,
                }))
            }
            StdKind::Other | StdKind::Suspend => {
                // ruled out: module.boundary.not-safe.error (hd_check
                // header::crossing_fault) rejects a suspension, a live
                // runtime handle (`module.boundary.not-safe`).
                debug_assert_ne!(
                    env.std_kind(def),
                    StdKind::Suspend,
                    "a suspension at the host boundary"
                );
                // ruled out: data.enum.no-recursion (hd_check header) and
                // its instance check through associated payloads (hd_check
                // value.rs `ProjectionCycles`, #1554) reject every enum
                // that holds itself by value, so none is boxed here.
                debug_assert!(
                    matches!(layout::kind(pool, env, s), layout::Kind::Value),
                    "a boxed enum at the host boundary"
                );
                if env.vector(def).is_some() {
                    // gap: #875: a vector's boundary form waits for its
                    // serialization (the SIMD record's Appendix E, git history at d07db5771).
                    return Err(hd_base::NotImplemented::new(
                        hd_base::Stage::Emit,
                        "a `std.simd` vector at the host boundary",
                    ));
                }
                return data_of(input, m, s, def, args, path, at);
            }
        },
        // ruled out: `never` crosses only as a host method's whole result,
        // which `result_type` takes first, and module.boundary.not-safe.error
        // (hd_check header::crossing_fault) rejects it anywhere else, a
        // function and a provider context (`module.boundary.rows`); a bare
        // trait value is no value type (grammar.type.dyn.reference-values);
        // `signature` and `subst` leave no parameter, projection or opaque
        // type in a checked host method's signature (`dyn-member-unavailable`
        // rejects a method with its own type parameters or an `impl Trait`
        // result, and module.host.package.no-assoc (hd_check
        // header::boundary) a host or handle trait with an associated
        // type); a row is no value type, and checking solves every
        // inference variable.
        TyData::Never
        | TyData::Poison
        | TyData::Fn { .. }
        | TyData::Closure { .. }
        | TyData::TraitValue { .. }
        | TyData::Opaque { .. }
        | TyData::Param(_)
        | TyData::Const(_)
        | TyData::Assoc { .. }
        | TyData::Row(_)
        | TyData::Context(_)
        | TyData::Infer(_)
        | TyData::Canon(_) => {
            debug_assert!(false, "{:?} at the host boundary", pool.get(t));
            LTy::Void
        }
    })
}

/// The host handle of trait `def`, returned by a host method at `at`
/// ([`LHandle`]), behind its `host_provider` wrapper `wrap`.
fn handle_of(
    input: &Input<'_>,
    m: &mut Module,
    def: DefId,
    at: Option<AtProfile<'_>>,
    wrap: Hash128,
) -> StageResult<LHandle> {
    let path = (input.path)(def).replace('/', ".");
    // ruled out: module.boundary.not-safe.error (hd_check
    // header::crossing_fault) rejects a trait value passed to the host.
    debug_assert!(
        at.is_none_or(|a| !a.out),
        "a host handle passed to the host"
    );
    let host = match (at, hd_host_abi::handle_trait(&path)) {
        (Some(at), _) if at.package => HandleHost::Profile(at),
        (_, Some(abi)) => HandleHost::Abi(abi),
        (at, None) => {
            // A value of a program's own trait that a profile's host
            // method returns can only be a handle the profile made, whose
            // methods it imports from `hd:<Trait>` as a profile does.
            // ruled out: module.boundary.not-safe.error (hd_check
            // header::boundary) rejects a returned trait value whose trait
            // is std's but not a host handle trait, and std's own host
            // methods return only `hd_host_abi::HANDLES` traits.
            debug_assert!(
                at.is_some() && !path.starts_with("std."),
                "a returned trait value that is not a host handle"
            );
            HandleHost::Profile(at.unwrap_or(AtProfile {
                codecs: &input.collected.boundary,
                out: false,
                package: false,
                arguments: None,
            }))
        }
    };
    let release = match host {
        HandleHost::Profile(at) if at.package => {
            (input.package_trait)(def).map(|i| package_module(&i, true))
        }
        HandleHost::Profile(_) | HandleHost::Abi(_) => None,
    };
    Ok(LHandle {
        vtable: handle_vtable(input, m, def, host)?,
        wrap,
        release,
    })
}

/// The boundary type of a counted reference to `target` ([`LObject`]):
/// the referent's, with the layout and descriptor of the object the
/// decoder puts it in, as `box` makes one (`ref.box.new`).
fn object_of(
    input: &Input<'_>,
    m: &mut Module,
    target: Ty,
    path: &mut Path,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    let (pool, env) = (input.pool, input.env);
    let mem = layout::mem(pool, env, target)?;
    let tracked = crate::cycle::holding(pool, env, &[target]);
    let counted = crate::rt::counted_of(input, m, target)?;
    let elem = Elem {
        size: mem.size,
        leaves: mem.leaves,
        counted,
        parts: Vec::new(),
        cyclic: tracked,
        leaf: false,
    };
    let ty = of_at(input, m, target, path, at)?;
    Ok(LTy::Object(Box::new(LObject {
        elem,
        recursive: crate::cycle::recursive_object(pool, env, target),
        tracked,
        ty,
    })))
}

/// The boundary type of the unboxed struct or enum `s`, instance `def[args]`.
/// A type that one of its parts reaches again is recursive: that part,
/// and every later occurrence, is [`LTy::Named`], whose definition this
/// builds (`module.boundary.allowed` admits it; #1550).
///
/// Cost: one memo lookup per nominal type reached and one scan of the
/// path of nominal types being built, which is as deep as the type's
/// nesting of distinct nominal types. A recursive type's definition is
/// built once per boundary direction.
fn data_of(
    input: &Input<'_>,
    m: &mut Module,
    s: Ty,
    def: DefId,
    args: TyList,
    path: &mut Path,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    let (pool, env) = (input.pool, input.env);
    let key = (s, at.map(|a| (a.out, a.package)));
    let named = |id: usize| -> StageResult<LTy> {
        Ok(LTy::Named(Box::new(LNamed {
            id,
            vals: layout::vals(pool, env, s)?,
        })))
    };
    if let Some(&id) = m.named_codecs.at.get(&key) {
        return named(id);
    }
    if let Some((_, id)) = path.iter_mut().find(|(t, _)| *t == s) {
        m.in_order();
        let id = *id.get_or_insert_with(|| {
            m.named_codecs.defs.push(None);
            m.named_codecs.defs.len() - 1
        });
        return named(id);
    }
    path.push((s, None));
    let built = if let Some(variants) = env.enum_variants(def, args) {
        enum_of(input, m, &variants, path, at)
    } else {
        // A struct with no fields crosses as an empty record: no bytes
        // and no Wasm values.
        let mut out = Vec::new();
        // A failed part fails the link, so its path needs no unwinding,
        // as in `enum_of`.
        for f in env.data_fields(def).unwrap_or_default() {
            out.push(of_at(input, m, subst(pool, env, def, args, f), path, at)?);
        }
        Ok(LTy::Record(out))
    };
    // The entry pushed above, with its number if a part reached it.
    let id = path.pop().and_then(|(_, id)| id);
    let built = built?;
    let Some(id) = id else {
        return Ok(built);
    };
    let node = named(id)?;
    assert_eq!(
        built.vals(),
        node.vals(),
        "a named boundary type's values are its layout's (layout::vals)"
    );
    m.named_codecs.defs[id] = Some(built);
    m.named_codecs.at.insert(key, id);
    Ok(node)
}

/// The boundary type of an enum of `variants`, laid out as
/// `layout::enum_mem` lays it out.
fn enum_of(
    input: &Input<'_>,
    m: &mut Module,
    variants: &[Vec<Ty>],
    path: &mut Path,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    let layout = layout::enum_mem(input.pool, input.env, variants)?;
    let mut vs = Vec::new();
    for fields in variants {
        let mut v = Vec::new();
        for f in fields {
            v.push(of_at(input, m, *f, path, at)?);
        }
        vs.push(v);
    }
    Ok(LTy::Enum(Box::new(LEnum {
        layout: Box::new(layout),
        variants: vs,
    })))
}

/// The values and layout of collection `s`, which a codec lends as `&C`.
fn held_of(input: &Input<'_>, s: Ty) -> StageResult<LHeld> {
    let mem = layout::mem(input.pool, input.env, s)?;
    Ok(LHeld {
        vals: mem.vals(),
        size: mem.size,
        leaves: mem.leaves,
    })
}

/// How value parameter `k` of the instance `t` counts when the instance
/// only borrows it (`lends`): a codec that hands it its own value then
/// releases that value after the call. `Counted::None` when the instance
/// owns it (`layout::Pass`).
fn left_after(
    input: &Input<'_>,
    m: &mut Module,
    t: &hd_mono::CallTarget,
    k: usize,
) -> StageResult<crate::rt::Counted> {
    let p = crate::emit::callee_params(input, m, t.key, t.item, t.args)[k];
    let lent = k < 64 && input.env.lends(t.item, t.args) & (1 << k) != 0;
    match layout::pass(input.pool, input.env, true, p) {
        layout::Pass::Owned if lent => crate::rt::counted_of(input, m, p),
        _ => Ok(crate::rt::Counted::None),
    }
}

/// The boundary type of sequence `s` ([`LSeq`]).
fn seq_of(
    input: &Input<'_>,
    m: &mut Module,
    s: Ty,
    seq: &hd_mono::SeqCodec,
    path: &mut Path,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    let (pool, env) = (input.pool, input.env);
    let mem = layout::mem(pool, env, seq.elem)?;
    let byte = matches!(
        pool.get(layout::strip_newtype(pool, env, seq.elem)),
        TyData::Prim(Prim::U8)
    );
    let ty = if byte {
        None
    } else {
        Some(of_at(input, m, seq.elem, path, at)?)
    };
    let build = match &seq.build {
        Some([room, run, with_capacity, extend]) => Some(Box::new(LBuild {
            calls: [room.key, run.key, with_capacity.key, extend.key],
            run: layout::vals(pool, env, run.ret)?,
            left: left_after(input, m, extend, 1)?,
        })),
        None => None,
    };
    Ok(LTy::Seq(Box::new(LSeq {
        held: held_of(input, s)?,
        size: mem.size,
        leaves: mem.leaves,
        ty,
        span: seq.span.as_ref().map(|[base, len]| [base.key, len.key]),
        build,
    })))
}

/// The boundary type of map `s` ([`LTable`]).
fn table_of(
    input: &Input<'_>,
    m: &mut Module,
    s: Ty,
    table: &hd_mono::TableCodec,
    path: &mut Path,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    let (pool, env) = (input.pool, input.env);
    let key = of_at(input, m, table.key, path, at)?;
    let val = of_at(input, m, table.value, path, at)?;
    let walk = match &table.walk {
        Some((cursor, next, [iter, len, step])) => {
            let bug = || {
                hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a map cursor whose `next` result is no optional, or past the codec's u32 counts",
                )
            };
            let flat = layout::flat(pool, env, *next)?.ok_or_else(bug)?;
            let some = layout::variants(pool, env, *next)
                .and_then(|vs| vs.iter().position(|v| !v.is_empty()))
                .ok_or_else(bug)?;
            Some(Box::new(LWalk {
                cursor: held_of(input, *cursor)?,
                calls: [iter.key, len.key, step.key],
                next: Box::new((*flat).clone()),
                some: u32::try_from(some).map_err(|_| bug())?,
                key_vals: u32::try_from(layout::vals(pool, env, table.key)?.len())
                    .map_err(|_| bug())?,
                val_leaves: layout::mem(pool, env, table.value)?.leaves,
                key_counted: crate::rt::counted_of(input, m, table.key)?,
                cursor_counted: crate::rt::counted_of(input, m, *cursor)?,
            }))
        }
        None => None,
    };
    let build = match &table.build {
        Some([with_capacity, insert]) => Some(Box::new(LFill {
            calls: [with_capacity.key, insert.key],
            left: [
                left_after(input, m, insert, 1)?,
                left_after(input, m, insert, 2)?,
            ],
        })),
        None => None,
    };
    Ok(LTy::Table(Box::new(LTable {
        held: held_of(input, s)?,
        key,
        val,
        walk,
        build,
    })))
}

/// A private-field type `t` (stripped `s`) at a profile's boundary.
fn codec(input: &Input<'_>, t: Ty, s: Ty, at: AtProfile<'_>) -> StageResult<LTy> {
    let (pool, env) = (input.pool, input.env);
    let codecs = at.codecs.get(&t).or_else(|| at.codecs.get(&s));
    let codec = codecs
        .and_then(|c| match (at.out, at.package) {
            (true, true) => c.package_encode,
            (true, false) => c.encode,
            (false, true) => c.package_decode,
            (false, false) => c.decode,
        })
        .expect(
            "ruled out: hd_mono's note_boundary_value collects the host codec of each \
             private-field type a host signature reaches, in its direction and namespace",
        );
    let value = layout::mem(pool, env, s)?;
    Ok(LTy::Codec(Box::new(LCodec {
        vals: value.vals(),
        size: value.size,
        leaves: value.leaves,
        codec,
    })))
}

/// One host method's row as [`host_slot`] lowers it: from the ABI table,
/// or derived from a runtime profile's own trait.
pub struct Row<'a> {
    pub name: &'a str,
    pub params: &'a [hd_host_abi::Codec],
    pub result: hd_host_abi::Codec,
    pub wait: hd_host_abi::Wait,
}

impl Row<'_> {
    #[must_use]
    pub fn of(hm: &hd_host_abi::HostMethod) -> Row<'_> {
        Row {
            name: hm.name,
            params: hm.params,
            result: hm.result,
            wait: hm.wait,
        }
    }
}

/// The method `m`'s parameter types after the receiver and its result
/// type, at the trait value (`Self` the class `REF`).
pub fn signature(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    m: DefId,
    arguments: Option<TyList>,
) -> (Vec<Ty>, Ty) {
    let full = arguments.unwrap_or_else(|| pool.list(&[hd_mono::class_ref(pool)]));
    let params = env
        .params(m)
        .unwrap_or_default()
        .into_iter()
        .skip(1)
        .map(|p| subst(pool, env, m, full, p))
        .collect();
    let ret = subst(pool, env, m, full, env.ret(m).unwrap_or(Ty::VOID));
    (params, ret)
}

/// A host provider's vtable slot for method `m` that no reachable code
/// calls (`hd_mono::Collected::calls_dyn`): `(data, params) -> results`, a
/// trap with no import.
pub fn uncalled_slot(input: &Input<'_>, m: DefId) -> StageResult<Helper> {
    uncalled_slot_at(input, m, None)
}

pub fn uncalled_slot_at(
    input: &Input<'_>,
    m: DefId,
    arguments: Option<TyList>,
) -> StageResult<Helper> {
    let (pool, env) = (input.pool, input.env);
    let (params, ret) = signature(pool, env, m, arguments);
    let mut all = vec![Val::I32];
    for p in &params {
        all.extend(layout::vals(pool, env, *p)?);
    }
    let results = if env.suspends(m) {
        vec![Val::I32]
    } else {
        layout::vals(pool, env, ret)?
    };
    Ok(Helper::DynTrap {
        params: all,
        results,
    })
}

/// One vtable slot of a host provider (`crates/hd_run_wasmtime/DESIGN.md`
/// §17.2) for method `m` of the trait imported from `hd:<key>`: a host
/// call for a method that never waits, a cold leaf frame for one that
/// may. With `handle`, the slot is a host handle's inner call: the
/// handle number is its first argument, an `i32` (`Helper::HandleSlot`).
/// At a profile's boundary `at`, private-field types cross as their host codec's string.
pub fn host_slot(
    input: &Input<'_>,
    mm: &mut Module,
    key: &str,
    row: &Row<'_>,
    m: DefId,
    handle: bool,
    at: Option<AtProfile<'_>>,
) -> StageResult<Helper> {
    use hd_host_abi::{Codec, Scalar, Wait};
    let (pool, env) = (input.pool, input.env);
    // The row states each scalar's Wasm value.
    let scalar = |s: Scalar| match s {
        Scalar::I32 => Val::I32,
        Scalar::I64 => Val::I64,
        Scalar::F64 => Val::F64,
    };
    // ruled out, for each row check below: a std host method's row in
    // `hd_host_abi::TABLE` or `HANDLES` mirrors its declaration in lib/std,
    // which ships with it, and a profile's or package's row is built from
    // the method's own signature (`rt::profile_tree`, `HandleTree::slots`,
    // `result_codec`).
    let waits = row.wait == Wait::May;
    debug_assert_eq!(
        env.suspends(m),
        waits,
        "the host method `{key}.{}` waits",
        row.name
    );
    let (params, ret) = signature(pool, env, m, at.and_then(|a| a.arguments));
    let mut args = Vec::new();
    let mut types = Vec::new();
    let codecs = if handle {
        args.push(HostArg::Scalar(Val::I32));
        types.push(Ty::I32);
        row.params.get(1..).unwrap_or_default()
    } else {
        row.params
    };
    debug_assert_eq!(
        params.len(),
        codecs.len(),
        "the host method `{key}.{}`'s parameters",
        row.name
    );
    for (pt, c) in params.iter().zip(codecs) {
        let vals = layout::vals(pool, env, *pt)?;
        args.push(match *c {
            // A parameter with no values passes nothing.
            Codec::Void => {
                debug_assert!(vals.is_empty(), "a `void` row parameter with values");
                continue;
            }
            // A lone string crosses as its bytes alone (§17.4).
            // A newtype of a string, as `Path`, is not one: it crosses with
            // its length.
            Codec::Buffer(_) if row.params.len() == 1 && *pt == Ty::STRING => HostArg::Str,
            Codec::Buffer(_) => {
                let b = of(input, mm, *pt, at.map(|a| AtProfile { out: true, ..a }))?;
                #[cfg(debug_assertions)]
                assert!(
                    !b.holds_handle(&mm.named_codecs),
                    "ruled out: module.boundary.not-safe.error (hd_check header::boundary) \
                     rejects a host handle passed to the host; no std host method takes one"
                );
                HostArg::Buf(b)
            }
            Codec::Scalar(s) => {
                let v = scalar(s);
                debug_assert_eq!(vals, [v], "a scalar row parameter of other values");
                HostArg::Scalar(v)
            }
        });
        types.push(*pt);
    }
    let rvals = layout::vals(pool, env, ret)?;
    let module = format!("hd:{key}");
    let method = row.name.to_owned();
    if !waits {
        let result = match row.result {
            Codec::Void => {
                debug_assert!(rvals.is_empty(), "a `void` row result with values");
                CallRes::Void
            }
            Codec::Scalar(s) => {
                let v = scalar(s);
                debug_assert_eq!(rvals, [v], "a scalar row result of other values");
                CallRes::Scalar(v)
            }
            Codec::Buffer(_) => CallRes::Buf(result_type(input, mm, m, ret, at)?),
        };
        return Ok(Helper::HostCall {
            module,
            method,
            args,
            result,
            owned: synchronous_owned_arguments(input, mm, &types)?,
        });
    }
    let res = match row.result {
        Codec::Void => {
            debug_assert!(rvals.is_empty(), "a `void` row result with values");
            HostRes::Void
        }
        // A call that may wait answers in the buffer: no row that waits
        // states a scalar result.
        Codec::Scalar(_) | Codec::Buffer(_) => {
            debug_assert!(
                matches!(row.result, Codec::Buffer(_)),
                "a waiting host method `{key}.{}` with a scalar result",
                row.name
            );
            let b = result_type(input, mm, m, ret, at)?;
            if b.is_tags() && rvals == [Val::I32, Val::I32] {
                HostRes::Tags
            } else {
                HostRes::Buf(b)
            }
        }
    };
    let (area, counts) = args_area(input, mm, &types, m)?;
    Ok(Helper::HostCold {
        module,
        method,
        args,
        area,
        counts: Box::new(counts),
        res,
    })
}

/// One vtable slot of a trait bound to a C provider
/// (`module.host.package.c-types`, `docs/compiler/native-ffi.md`, "Wasm"), for
/// method `m` at row `cm` of its C table: each argument is an import
/// parameter, with no exchange buffer. A number or `bool` is its value, a
/// reference to a number its address, a `string` its bytes' address and
/// length, and a reference to a list its elements' address and length
/// ([`HostArg::List`]). A method that returns at once answers its number
/// as the import's result; a suspending one is the `.start` and
/// `.finish` pair, whose completion crosses in the buffer as any
/// suspending host result does.
///
/// Cost: one pass over the method's parameters.
pub fn c_slot(
    input: &Input<'_>,
    mm: &mut Module,
    key: &str,
    cm: &hd_host_abi::c::Method,
    m: DefId,
    at: AtProfile<'_>,
    handle: bool,
) -> StageResult<Helper> {
    use hd_host_abi::c::{Param, Ret};
    let (pool, env) = (input.pool, input.env);
    let (params, ret) = signature(pool, env, m, None);
    // ruled out: the driver's C table and this signature both come from
    // the method's declaration, parameter by parameter after `self`.
    debug_assert_eq!(
        params.len(),
        cm.params.len(),
        "the C method `{}`'s parameters",
        cm.name
    );
    let one = |t: Ty| -> StageResult<Val> {
        let vals = layout::vals(pool, env, t)?;
        // ruled out: a C value table row of a number, `bool` or a
        // reference to a number is one Wasm value.
        debug_assert_eq!(vals.len(), 1, "a C scalar of other values");
        Ok(vals.first().copied().unwrap_or(Val::I32))
    };
    let mut args = Vec::with_capacity(params.len() + 1);
    // A handle method's slot takes the handle's number first
    // (`Helper::HandleSlot`), which the host resolves to the C object.
    let mut types = Vec::with_capacity(params.len() + 1);
    if handle {
        args.push(HostArg::Scalar(Val::I32));
        types.push(Ty::I32);
    }
    types.extend(params.iter().copied());
    for (pt, (_, p)) in params.iter().zip(&cm.params) {
        match *p {
            Param::Bool | Param::Num(_) | Param::Ref { .. } => {
                args.push(HostArg::Scalar(one(*pt)?));
            }
            Param::Str => args.extend([HostArg::Scalar(Val::I32), HostArg::Scalar(Val::I32)]),
            Param::List { num, mutable } => {
                // A sequence that crosses through `AsSpan` lends its span;
                // hd_mono's note_boundary_value recorded its instances.
                let span = match pool.get(*pt) {
                    TyData::Ref { inner, .. } => {
                        let collected = &input.collected.boundary;
                        let s = layout::strip_newtype(pool, env, inner);
                        collected
                            .get(&inner)
                            .or_else(|| collected.get(&s))
                            .and_then(|c| c.seq.as_ref()?.span.as_ref())
                            .map(|[base, len]| [base.key, len.key])
                    }
                    _ => None,
                };
                args.push(match span {
                    Some(span) => HostArg::Span(span),
                    None => HostArg::List(mutable.then(|| num_elem(num))),
                });
            }
        }
    }
    let module = format!("hd:{key}");
    let method = cm.name.clone();
    if !cm.suspends {
        let result = match cm.result {
            Ret::Void => CallRes::Void,
            Ret::Bool | Ret::Num(_) => CallRes::Scalar(one(ret)?),
            Ret::Handle(_) => {
                // ruled out: module.host.package.c-handles (hd_check
                // header::c_result) gives a handle row only to a
                // returned trait value reference, a handle.
                let LTy::Handle(h) = of(input, mm, ret, Some(AtProfile { out: false, ..at }))?
                else {
                    return Err(hd_base::NotImplemented::bug(
                        hd_base::Stage::Emit,
                        "a C handle row of another boundary type",
                    ));
                };
                CallRes::Handle(*h)
            }
            // ruled out: module.host.package.c-types (hd_check
            // header::c_result) gives a method that returns at once no
            // bytes or `Result` row.
            Ret::Bytes | Ret::Result(_) => {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a C method that returns at once with a completion row",
                ));
            }
        };
        return Ok(Helper::HostCall {
            module,
            method,
            args,
            result,
            owned: synchronous_owned_arguments(input, mm, &types)?,
        });
    }
    // ruled out: a C completion encoded as only enum tags. c_result
    // admits numbers, List[u8], or Result of one with an i32 error;
    // none has payloads consisting only of payload-free enums (is_tags).
    let res = HostRes::Buf(result_type(input, mm, m, ret, Some(at))?);
    let (area, counts) = args_area(input, mm, &types, m)?;
    Ok(Helper::HostCold {
        module,
        method,
        args,
        area,
        counts: Box::new(counts),
        res,
    })
}

/// The element of a `List` of the C number `num`: its bytes, uncounted.
fn num_elem(num: hd_host_abi::c::Num) -> Elem {
    use hd_host_abi::c::Num;
    let (val, signed) = match num {
        Num::I8 | Num::I16 | Num::I32 => (Val::I32, true),
        Num::U8 | Num::U16 | Num::U32 | Num::Usize => (Val::I32, false),
        Num::I64 => (Val::I64, true),
        Num::U64 => (Val::I64, false),
        Num::F32 => (Val::F32, false),
        Num::F64 => (Val::F64, false),
    };
    Elem {
        size: u32::from(num.bytes()),
        leaves: vec![Leaf {
            offset: 0,
            val,
            bytes: num.bytes(),
            signed,
        }],
        counted: crate::rt::Counted::None,
        parts: Vec::new(),
        cyclic: false,
        leaf: false,
    }
}

/// Whether `ty`, a host method's result, is `never`
/// (`module.boundary.never-result`).
fn never(input: &Input<'_>, ty: Ty) -> bool {
    layout::strip_newtype(input.pool, input.env, ty) == Ty::NEVER
}

/// The row codec of a profile or package host method's result `ret`: none
/// for a result with no values, except `never`, whose call a host that
/// answers anyway breaks (`module.boundary.never-result`); else the
/// exchange buffer.
pub fn result_codec(input: &Input<'_>, ret: Ty) -> StageResult<hd_host_abi::Codec> {
    Ok(
        if layout::vals(input.pool, input.env, ret)?.is_empty() && !never(input, ret) {
            hd_host_abi::Codec::Void
        } else {
            hd_host_abi::Codec::Buffer("")
        },
    )
}

/// The codec belongs to the method's caller set, never merely its result type.
fn result_type(
    input: &Input<'_>,
    module: &mut Module,
    method: DefId,
    ty: Ty,
    at: Option<AtProfile<'_>>,
) -> StageResult<LTy> {
    if never(input, ty) {
        let label = (input.path)(method).replace('/', ".");
        return Ok(LTy::Never(label.into()));
    }
    of(input, module, ty, at.map(|a| AtProfile { out: false, ..a }))
}

/// A host leaf frame's arguments as one record of `types`. The frame
/// takes value arguments and their Drop hooks, and retains borrowed references.
fn args_area(
    input: &Input<'_>,
    m: &mut Module,
    types: &[Ty],
    method: DefId,
) -> StageResult<(Elem, crate::rt::HostCounts)> {
    let (pool, env) = (input.pool, input.env);
    // Inline Drop arguments move even under the borrowed cold convention,
    // exactly as OwnCx::cold_moves and Em::push_cold_operand require.
    let transfers = |ty| env.cold_transfers(method, ty) || layout::holds_drop(pool, env, ty);
    for &ty in types {
        // ruled out: accepted host collection arguments are owned values;
        // local references cannot cross a host boundary. Drop values also move.
        assert!(
            !hd_mono::holds_coll(pool, env, ty) || transfers(ty),
            "host collection arguments transfer"
        );
    }
    let (mem, at) = layout::payload_mem(pool, env, types)?;
    let mut parts = Vec::new();
    let (mut borrowed, mut owned) = (Vec::new(), Vec::new());
    for (&ty, p) in types.iter().zip(&at) {
        let counted = crate::rt::counted_of(input, m, ty)?;
        if counted.counts() {
            let part = (p.first_leaf(), counted);
            if transfers(ty) {
                owned.push(part.clone());
            } else {
                borrowed.push(part.clone());
            }
            parts.push(part);
        }
    }
    let area = Elem {
        size: mem.size,
        leaves: mem.leaves,
        counted: crate::rt::Counted::None,
        parts,
        // The leaf frame that keeps a host call's arguments takes part as
        // they say: only an open value holds the frame.
        cyclic: crate::cycle::holding(pool, env, types),
        leaf: false,
    };
    Ok((area, crate::rt::HostCounts { borrowed, owned }))
}

/// `std.remote.step_send(frame)`'s cold frame (`std-remote.steps.run.named`): a
/// host leaf of `hd:rt` `step`, whose host runs `frame`, the `List[u8]`
/// `bytes`, in a new step instance and completes with its answer's bytes.
/// An intrinsic's argument is lent, so the leaf keeps a count of its own
/// until it ends. Cost: one frame and one host operation.
pub fn step_leaf(input: &Input<'_>, mm: &mut Module, bytes: Ty) -> StageResult<Helper> {
    let (pool, env) = (input.pool, input.env);
    let codec = of(input, mm, bytes, None)?;
    let (mem, at) = layout::payload_mem(pool, env, &[bytes])?;
    let counted = crate::rt::counted_of(input, mm, bytes)?;
    let parts: Vec<_> = at
        .iter()
        .map(|p| (p.first_leaf(), counted.clone()))
        .collect();
    let area = Elem {
        size: mem.size,
        leaves: mem.leaves,
        counted: crate::rt::Counted::None,
        parts: parts.clone(),
        cyclic: crate::cycle::holding(pool, env, &[bytes]),
        leaf: false,
    };
    Ok(Helper::HostCold {
        module: "hd:rt".to_owned(),
        method: "step".to_owned(),
        args: vec![HostArg::Buf(codec.clone())],
        area,
        counts: Box::new(crate::rt::HostCounts {
            borrowed: parts,
            owned: Vec::new(),
        }),
        res: HostRes::Buf(codec),
    })
}

/// Synchronous slots borrow ordinary values, but take inline Drop values.
/// Only those values need cleanup when the host import returns.
fn synchronous_owned_arguments(
    input: &Input<'_>,
    m: &mut Module,
    types: &[Ty],
) -> StageResult<Option<Elem>> {
    let (pool, env) = (input.pool, input.env);
    let (mem, at) = layout::payload_mem(pool, env, types)?;
    let mut parts = Vec::new();
    for (&ty, p) in types.iter().zip(&at) {
        if layout::holds_drop(pool, env, ty) {
            let counted = crate::rt::counted_of(input, m, ty)?;
            parts.push((p.first_leaf(), counted));
        }
    }
    Ok((!parts.is_empty()).then_some(Elem {
        size: mem.size,
        leaves: mem.leaves,
        counted: crate::rt::Counted::None,
        parts,
        cyclic: false,
        leaf: false,
    }))
}

/// Releases `parts` of the values a host slot takes, in its parameters
/// from 1 on laid out as `area`, after its synchronous call or its
/// immediate Ready drive; a hooked one runs its hooks in a frame slot.
/// Return values remain underneath on the stack.
pub(crate) fn release_host_arguments(
    f: &mut Func,
    m: &Module,
    parts: &[(u32, crate::rt::Counted)],
) {
    let start = f.body.len();
    for (first, counted) in parts {
        let first = *first;
        counted.emit(f, m, &|f, k| f.get(first + k + 1), false);
    }
    if m.track_origins {
        f.note_runtime_count(
            start,
            crate::views::CountAction::Release,
            "host arguments",
            hd_tir::own::Reason::LastUse,
        );
    }
}

/// Where a host handle's methods come from.
#[derive(Clone, Copy)]
enum HandleHost<'a> {
    /// A std handle trait's rows in `hd_host_abi::HANDLES`, each named
    /// `<Trait>.<method>` in the capability's module.
    Abi(&'static hd_host_abi::HostTrait),
    /// A runtime profile's or a package's own trait: each method is
    /// imported from `hd:<Trait>` by name, every argument and result in the
    /// buffer, private-field types through the codecs at `AtProfile`.
    Profile(AtProfile<'a>),
}

/// The vtable of host handle trait `trait_`: each slot a
/// [`Helper::HandleSlot`] over its host call, then the vtables of its
/// direct supertraits, whose methods are the handle trait's host methods
/// too, as `TcpStream.dispose!` (flow.using.async-disposable.row).
fn handle_vtable(
    input: &Input<'_>,
    m: &mut Module,
    trait_: DefId,
    host: HandleHost<'_>,
) -> StageResult<usize> {
    let package = matches!(host, HandleHost::Profile(a) if a.package);
    // One vtable per handle trait and boundary, reserved before its slots
    // are built: a slot whose result is a handle of a trait being built,
    // its own included, names the reserved table (#1551). A handle trait
    // declares no type parameters (`module.host.package.not-generic`), so
    // the trait and the boundary decide its slots.
    let memo = (trait_, package);
    if let Some(&k) = m.handle_vtables.get(&memo) {
        return Ok(k);
    }
    let reserved = m.vtable_reserve();
    m.handle_vtables.insert(memo, reserved.index());
    let built = handle_vtable_slots(input, m, trait_, host, reserved.index())?;
    Ok(reserved.fill(m, built))
}

/// The vtable [`handle_vtable`] reserves for `trait_` at `table`: built,
/// and then moved into the reserved index.
fn handle_vtable_slots(
    input: &Input<'_>,
    m: &mut Module,
    trait_: DefId,
    host: HandleHost<'_>,
    table: usize,
) -> StageResult<usize> {
    let tp = (input.path)(trait_);
    let package = matches!(host, HandleHost::Profile(a) if a.package);
    let identity = package.then(|| (input.package_trait)(trait_)).flatten();
    let module = identity.as_ref().map(|i| package_module(i, true));
    let tname = module
        .as_deref()
        .and_then(|m| m.strip_prefix("hd:"))
        .unwrap_or_else(|| tp.rsplit(['.', '/']).next().unwrap_or(""))
        .to_owned();
    // A returned public capability keeps its package handle identity,
    // but only its wire methods/codecs cross the host boundary. The
    // collected library factory wraps this value after handle decoding.
    let key = input.pool.intern_ty(&TyData::TraitValue {
        def: trait_,
        args: TyList::EMPTY,
        bindings: vec![],
    });
    let bridge = input.env.host_bridge(key);
    // Constructing the ordinary adapter collects its vtable bodies even
    // when no public method is called. Those bodies alone must not grant
    // an unused returned package handle any wire methods.
    let enabled = !package
        || bridge.is_none()
        || input
            .env
            .trait_methods(trait_)
            .into_iter()
            .any(|method| input.collected.calls_dyn(method));
    // ruled out: a bridge's wire is a trait value (`ProgramEnv::host_bridge`).
    let (trait_, handle) = bridge.map_or((trait_, key), |b| {
        (input.pool.trait_value_parts(b.wire).0, b.wire)
    });
    let mut methods = Vec::new();
    // A C provider's handle trait: its table, recorded with the module.
    let c = package.then(|| (input.package_c)(trait_)).flatten();
    let tree = HandleTree {
        input,
        target: trait_,
        handle,
        table,
        key: &tname,
        host,
        enabled,
        c: c.as_ref()
            .map(|t| t.methods.iter().map(|cm| (cm.name.as_str(), cm)).collect()),
    };
    let vtable = tree.build(m, package.then_some(&mut methods))?;
    // The tree borrows the table by method name; end it before the table
    // moves into the module.
    drop(tree);
    if let Some(table) = c {
        m.edit(crate::module::Edit::CTable(table));
    }
    if let (Some(identity), Some(module)) = (identity, module) {
        record_package_interface(
            m,
            hd_host_abi::schema::Interface {
                identity,
                module,
                selectors: Vec::new(),
                handle: true,
                methods,
            },
        );
    }
    Ok(vtable)
}

/// The vtables of a host handle trait `target` and of every supertrait
/// instance it reaches, all importing from `key` through `host`.
struct HandleTree<'a, 'i> {
    input: &'a Input<'i>,
    target: DefId,
    /// The target's trait value, `Self` of the default bodies the tree
    /// links ([`hd_mono::Collected::host_defaults`]), and its vtable.
    handle: Ty,
    table: usize,
    key: &'a str,
    host: HandleHost<'a>,
    /// Whether called methods get host slots; otherwise every slot traps.
    enabled: bool,
    /// The handle trait's C table, when a C provider's method returns it
    /// (`module.host.package.c-handles`), by method name: each slot is then
    /// a C call.
    c: Option<hd_base::HashMap<&'a str, &'a hd_host_abi::c::Method>>,
}

/// A trait of a [`HandleTree`] whose vtable waits for its supertraits'.
struct HandleFrame {
    owner: DefId,
    /// The trait's arguments, `Self` first; `None` for the target.
    arguments: Option<TyList>,
    slots: Vec<Helper>,
    supers: Vec<(DefId, TyList)>,
    parents: Vec<usize>,
}

impl HandleTree<'_, '_> {
    /// The target's vtable. A package handle's called methods, the
    /// inherited ones under their wire names, go to `methods`.
    ///
    /// Cost: one visit per distinct supertrait instance the target
    /// reaches, each building its slots once; a diamond's shared ancestor
    /// is built once and its vtable shared. The walk is post-order over an
    /// explicit stack, as deep as the supertrait chain, so a deep chain
    /// does not deepen the native stack. `trait.super.acyclic` (`hd_resolve`)
    /// makes the walk finite.
    fn build(
        &self,
        m: &mut Module,
        mut methods: Option<&mut Vec<hd_host_abi::schema::Method>>,
    ) -> StageResult<usize> {
        let mut built: hd_base::HashMap<(DefId, TyList), usize> = hd_base::HashMap::default();
        let mut stack = Vec::new();
        let mut cur = self.frame(m, self.target, None, methods.as_deref_mut())?;
        loop {
            if let Some(&(def, args)) = cur.supers.get(cur.parents.len()) {
                if let Some(&v) = built.get(&(def, args)) {
                    cur.parents.push(v);
                } else {
                    let next = self.frame(m, def, Some(args), methods.as_deref_mut())?;
                    stack.push(std::mem::replace(&mut cur, next));
                }
                continue;
            }
            let v = crate::drive::vtable(
                self.input,
                m,
                cur.owner,
                std::mem::take(&mut cur.slots),
                std::mem::take(&mut cur.parents),
            )?;
            let Some(parent) = stack.pop() else {
                return Ok(v);
            };
            if let Some(args) = cur.arguments {
                built.insert((cur.owner, args), v);
            }
            cur = parent;
            cur.parents.push(v);
        }
    }

    /// `owner`'s slots, its called methods' package schemas, and its
    /// direct supertraits at `owner`'s `arguments`.
    fn frame(
        &self,
        m: &mut Module,
        owner: DefId,
        arguments: Option<TyList>,
        methods: Option<&mut Vec<hd_host_abi::schema::Method>>,
    ) -> StageResult<HandleFrame> {
        let input = self.input;
        let pool = input.pool;
        let slots = self.slots(m, owner, arguments)?;
        if let Some(methods) = methods {
            for method in input.env.trait_methods(owner) {
                if self.enabled && input.collected.calls_dyn(method) && !self.links_body(method) {
                    add_package_method(
                        methods,
                        package_method(input, method, self.target, owner, arguments)?,
                    );
                }
            }
        }
        let full = arguments.unwrap_or_else(|| pool.list(&[hd_mono::class_ref(pool)]));
        let supers = (input.env.decls().supertraits(owner).iter())
            .map(|&sup| {
                // ruled out: hd_resolve's supertrait lowering
                // (`Lower::supers`, through `Lower::trait_value`) makes
                // each supertrait a trait value over `Self`, and `subst`
                // keeps the constructor.
                let (def, args) = pool.trait_value_parts(subst(pool, input.env, owner, full, sup));
                let args = pool.list(
                    &std::iter::once(hd_mono::class_ref(pool))
                        .chain(pool.list_items(args).iter().copied())
                        .collect::<Vec<_>>(),
                );
                (def, args)
            })
            .collect();
        Ok(HandleFrame {
            owner,
            arguments,
            slots,
            supers,
            parents: Vec::new(),
        })
    }

    /// Whether `method`'s slot is its trait's default body at `Self` = the
    /// handle (`trait.decl.default`), as `Read.read_exact!` of a `File`:
    /// a default the host has no member for. An abstract method is a host
    /// call, and so is a default the host overrides, as `File.flush`.
    fn links_body(&self, method: DefId) -> bool {
        let mp = (self.input.path)(method);
        let member = mp.rsplit(['.', '/']).next().unwrap_or("");
        self.input.env.has_body(method)
            && match self.host {
                HandleHost::Abi(abi) => {
                    let full = format!("{}.{member}", self.key);
                    !abi.methods.iter().any(|x| x.name == full)
                }
                HandleHost::Profile(_) => self.c.as_ref().is_none_or(|c| !c.contains_key(member)),
            }
    }

    /// The slots of `owner`'s part of the handle's vtable, one per method
    /// that keeps one (`hd_mono::Collected::slots`).
    fn slots(
        &self,
        m: &mut Module,
        owner: DefId,
        arguments: Option<TyList>,
    ) -> StageResult<Vec<Helper>> {
        use hd_host_abi::{Codec, Scalar, Wait};
        let input = self.input;
        let (pool, env) = (input.pool, input.env);
        let mut slots = Vec::new();
        for method in input.collected.slots(env, owner) {
            let mp = (input.path)(method);
            let member = mp.rsplit(['.', '/']).next().unwrap_or("");
            let called = self.enabled && input.collected.calls_dyn(method);
            if called && self.links_body(method) {
                // ruled out: hd_mono's `note_host_defaults` collects each
                // called default body of every returned handle's tree.
                let t = &input.collected.host_defaults[&(method, self.handle)];
                let at = (hd_mono::SlotRecv::Payload, self.handle);
                let table = Some(self.table);
                let slot = crate::emit::slot_call(input, m, (method, t), at, None, None, table);
                slots.push(slot?);
                continue;
            }
            let inner = match self.host {
                _ if !called => None,
                HandleHost::Abi(abi) => {
                    let full = format!("{}.{member}", self.key);
                    let hm = abi.methods.iter().find(|x| x.name == full);
                    // ruled out: hd_host_abi's
                    // table_mirrors_std_capability_traits test checks a
                    // row for each method a std handle trait and its
                    // supertraits declare.
                    debug_assert!(hm.is_some(), "the std host method `{full}` has no ABI row");
                    hm.map(|hm| host_slot(input, m, abi.key, &Row::of(hm), method, true, None))
                        .transpose()?
                }
                HandleHost::Profile(at)
                    if let Some(&row) = self.c.as_ref().and_then(|c| c.get(member)) =>
                {
                    let at = AtProfile { arguments, ..at };
                    Some(c_slot(input, m, self.key, row, method, at, true)?)
                }
                HandleHost::Profile(at) => {
                    let at = AtProfile { arguments, ..at };
                    let name = if at.package {
                        package_wire_name(input, self.target, owner, member)
                    } else {
                        member.to_owned()
                    };
                    let (params, ret) = signature(pool, env, method, arguments);
                    let mut codecs = vec![Codec::Scalar(Scalar::I32)];
                    codecs.extend(params.iter().map(|_| Codec::Buffer("")));
                    let row = Row {
                        name: &name,
                        params: &codecs,
                        result: result_codec(input, ret)?,
                        wait: if env.suspends(method) {
                            Wait::May
                        } else {
                            Wait::Never
                        },
                    };
                    Some(host_slot(input, m, self.key, &row, method, true, Some(at))?)
                }
            };
            // A method no reachable code calls links no host method.
            let Some(inner) = inner else {
                slots.push(uncalled_slot_at(input, method, arguments)?);
                continue;
            };
            let (params, ret) = signature(pool, env, method, arguments);
            let mut pv = Vec::new();
            for p in &params {
                pv.extend(layout::vals(pool, env, *p)?);
            }
            let results = if env.suspends(method) {
                vec![Val::I32]
            } else {
                layout::vals(pool, env, ret)?
            };
            slots.push(Helper::HandleSlot {
                inner: Box::new(inner),
                params: pv,
                ctx: crate::emit::slot_ctx(pool, env, method),
                results,
            });
        }
        Ok(slots)
    }
}

/// Adds `method` to a package host interface's `methods`, once: a trait
/// that two supertrait paths reach gives its methods twice.
pub fn add_package_method(
    methods: &mut Vec<hd_host_abi::schema::Method>,
    method: hd_host_abi::schema::Method,
) {
    if let Some(other) = methods.iter().find(|m| m.name == method.name) {
        // ruled out: module.host.package.one-instance (hd_check
        // header::boundary) rejects a host or handle trait that reaches one
        // trait at two argument lists, the one way two methods share a
        // wire name (trait path and member) with different signatures.
        debug_assert!(
            other == &method,
            "conflicting inherited package host signatures for `{}`",
            method.name
        );
    } else {
        methods.push(method);
    }
}

/// How a host call that never waits answers (§17.4, "Results"): nothing,
/// a scalar as the import's result, or a structured value in the buffer,
/// its length the import's result.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CallRes {
    Void,
    Scalar(Val),
    Buf(LTy),
    /// A returned handle's number, the import's result, which the slot
    /// puts behind its trait value as a decoded handle is
    /// ([`wrap_handle`]): a C provider's handle (`module.host.package.c-handles`).
    Handle(LHandle),
}

impl CallRes {
    #[must_use]
    pub fn vals(&self) -> Vec<Val> {
        match self {
            CallRes::Void => vec![],
            CallRes::Scalar(v) => vec![*v],
            CallRes::Buf(b) => b.vals(),
            CallRes::Handle(_) => vec![Val::I32, Val::I32],
        }
    }

    fn import(&self) -> Vec<Val> {
        match self {
            CallRes::Void => vec![],
            CallRes::Scalar(v) => vec![*v],
            CallRes::Buf(_) | CallRes::Handle(_) => vec![Val::I32],
        }
    }
}

/// Writes the arguments `args`, whose values `get(k)` pushes for value
/// index `k`, to the exchange buffer, and pushes the import's
/// parameters: the scalars in order, then the encoded bytes' length when
/// any argument is structured (§17.4, "Arguments"). Returns the import's
/// parameter types.
pub fn push_args(f: &mut Func, args: &[HostArg], get: &dyn Fn(&mut Func, u32)) -> Vec<Val> {
    let len = f.local(Val::I32);
    let mut structured = false;
    // Each scalar argument's first value index, for the import's
    // parameters after the buffer is written.
    let mut scalars: Vec<(u32, &HostArg)> = Vec::new();
    let mut k = 0;
    for a in args {
        let n = u32::try_from(a.vals().len()).expect("values");
        match a {
            HostArg::Str => {
                get(f, k);
                get(f, k + 1);
                f.helper(Helper::ToBuf);
                f.set(len);
                structured = true;
            }
            HostArg::Buf(b) => {
                f.get(len);
                for j in 0..n {
                    get(f, k + j);
                }
                f.helper(Helper::Enc(b.clone()));
                f.set(len);
                structured = true;
            }
            HostArg::Scalar(_) | HostArg::List(_) | HostArg::Span(_) => scalars.push((k, a)),
        }
        k += n;
    }
    let mut params = Vec::new();
    let buffer = scalars
        .iter()
        .any(|(_, a)| matches!(a, HostArg::List(_)))
        .then(|| f.local(Val::I32));
    for (k, a) in scalars {
        match a {
            HostArg::Scalar(v) => {
                get(f, k);
                params.push(*v);
            }
            HostArg::Span([base, len]) => {
                get(f, k);
                f.call(Sym::Inst(*base));
                get(f, k);
                f.call(Sym::Inst(*len));
                params.extend([Val::I32, Val::I32]);
            }
            HostArg::List(unique) => {
                // ruled out: `buffer` is made when any argument is a list.
                let b = buffer.unwrap_or(len);
                if let Some(elem) = unique {
                    get(f, k);
                    get(f, k);
                    f.op(I::I32Load(mem(HEAP, 0, 2)));
                    f.helper(Helper::ListUnique { elem: elem.clone() });
                    f.op(I::I32Store(mem(HEAP, 0, 2)));
                }
                get(f, k);
                f.op(I::I32Load(mem(HEAP, 0, 2)));
                f.op(I::LocalTee(b));
                f.u32(LIST_ELEMS);
                f.op(I::I32Add);
                f.get(b);
                f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
                params.extend([Val::I32, Val::I32]);
            }
            // ruled out: the first loop keeps only scalars, lists and spans.
            HostArg::Str | HostArg::Buf(_) => {}
        }
    }
    if structured {
        f.get(len);
        params.push(Val::I32);
    }
    params
}

/// [`Helper::HostCall`]: `(data, arguments) -> results`, one import call
/// of a host method that never waits.
pub fn host_call(
    m: &Module,
    module: &str,
    method: &str,
    args: &[HostArg],
    result: &CallRes,
    owned: Option<&Elem>,
) -> Func {
    let mut params = vec![Val::I32];
    params.extend(args.iter().flat_map(HostArg::vals));
    let mut f = m.func(format!("rt:{module}/{method}"), params, result.vals());
    let imp = push_args(&mut f, args, &|f, k| f.get(k + 1));
    f.call(Sym::Import(Import::new(
        module,
        method,
        &imp,
        &result.import(),
    )));
    if let CallRes::Buf(b) = result {
        f.op(I::Drop);
        f.i32(0);
        f.helper(Helper::Dec(b.clone()));
        f.op(I::Drop);
    }
    if let CallRes::Handle(h) = result {
        let number = f.local(Val::I32);
        f.set(number);
        wrap_handle(&mut f, m, h, number);
    }
    if let Some(area) = owned {
        release_host_arguments(&mut f, m, &area.parts);
    }
    f
}

/// [`Helper::HandleSlot`]: `(data, params, ctx?) -> results`, a host
/// handle's vtable slot: the handle number from the box at `data`, then
/// the inner host call with it first. A host method has no row, so the
/// slot ignores a context.
pub fn handle_slot(m: &Module, inner: &Helper, params: &[Val], ctx: bool, results: &[Val]) -> Func {
    let mut all = vec![Val::I32];
    all.extend(params.iter().copied());
    if ctx {
        all.push(Val::I32);
    }
    let mut f = m.func("rt:handle_slot", all, results.to_vec());
    f.get(0);
    f.get(0);
    f.op(I::I32Load(mem(HEAP, 0, 2)));
    // Cost: the same argument forwarding, retaining one-based IDs.
    for k in (1..=u32::MAX).take(params.len()) {
        f.get(k);
    }
    f.helper(inner.clone());
    f
}

/// Pushes the exchange buffer's size in bytes.
fn buffer_size(f: &mut Func) {
    f.op(I::MemorySize(BUF));
    f.shl(16);
}

/// The `host-contract` panic of a result that does not decode.
fn malformed(f: &mut Func) {
    f.helper(Helper::Panic(
        "host-contract: a host result does not decode".into(),
    ));
}

/// Panics unless the `n` bytes (local `n`) from offset `off` lie inside
/// the buffer.
fn check_room(f: &mut Func, off: u32, n: u32) {
    f.get(n);
    buffer_size(f);
    f.get(off);
    f.op(I::I32Sub);
    f.op(I::I32GtU);
    f.op(I::If(BlockType::Empty));
    malformed(f);
    f.op(I::End);
}

/// [`Helper::Fit`]: `(end)`, grows the exchange buffer to at least `end`
/// bytes (§17.3); a refused growth is `heap-exhausted`.
pub fn fit(m: &Module) -> Func {
    let mut f = m.func("rt:fit", vec![Val::I32], vec![]);
    f.get(0);
    buffer_size(&mut f);
    f.op(I::I32GtU);
    f.op(I::If(BlockType::Empty));
    f.get(0);
    f.add(0xffff);
    f.shr_u(16);
    f.op(I::MemorySize(BUF));
    f.op(I::I32Sub);
    f.op(I::MemoryGrow(BUF));
    f.i32(-1);
    f.op(I::I32Eq);
    f.op(I::If(BlockType::Empty));
    f.helper(Helper::Panic(
        "heap-exhausted: the exchange buffer cannot grow".into(),
    ));
    f.op(I::End);
    f.op(I::End);
    f
}

/// [`Helper::LebPut`]: `(off, v: i64) -> off'`, `v` as unsigned LEB128.
pub fn leb_put(m: &Module) -> Func {
    let mut f = m.func("rt:leb_put", vec![Val::I32, Val::I64], vec![Val::I32]);
    let b = f.local(Val::I32);
    f.get(0);
    f.add(10);
    f.helper(Helper::Fit);
    f.op(I::Loop(BlockType::Empty));
    f.get(1);
    f.op(I::I32WrapI64);
    f.and(127);
    f.set(b);
    f.get(1);
    f.op(I::I64Const(7));
    f.op(I::I64ShrU);
    f.set(1);
    f.get(1);
    f.op(I::I64Const(0));
    f.op(I::I64Ne);
    f.op(I::If(BlockType::Empty));
    f.get(b);
    f.or(128);
    f.set(b);
    f.op(I::End);
    f.get(0);
    f.get(b);
    f.op(I::I32Store8(mem(BUF, 0, 0)));
    f.bump(0, 1);
    f.get(1);
    f.op(I::I64Const(0));
    f.op(I::I64Ne);
    f.op(I::BrIf(0));
    f.op(I::End);
    f.get(0);
    f
}

/// [`Helper::LebGet`]: `(off) -> (v: i64, off')`, an unsigned LEB128
/// number; a byte past the buffer is `host-contract`.
pub fn leb_get(m: &Module) -> Func {
    let mut f = m.func("rt:leb_get", vec![Val::I32], vec![Val::I64, Val::I32]);
    let [r, sh, b] = f.locals([Val::I64, Val::I64, Val::I32]);
    f.op(I::Loop(BlockType::Empty));
    f.get(0);
    buffer_size(&mut f);
    f.op(I::I32GeU);
    f.op(I::If(BlockType::Empty));
    malformed(&mut f);
    f.op(I::End);
    f.get(0);
    f.op(I::I32Load8U(mem(BUF, 0, 0)));
    f.set(b);
    f.bump(0, 1);
    f.get(r);
    f.get(b);
    f.and(127);
    f.op(I::I64ExtendI32U);
    f.get(sh);
    f.op(I::I64Shl);
    f.op(I::I64Or);
    f.set(r);
    f.get(sh);
    f.op(I::I64Const(7));
    f.op(I::I64Add);
    f.set(sh);
    f.get(b);
    f.and(128);
    f.op(I::BrIf(0));
    f.op(I::End);
    f.get(r);
    f.get(0);
    f
}

/// Reads a LEB128 length at local `off`, advances `off`, and leaves it on
/// the stack as an `i32`.
fn get_len(f: &mut Func, off: u32) {
    f.get(off);
    f.helper(Helper::LebGet);
    f.set(off);
    f.op(I::I32WrapI64);
}

/// Writes the `i64` that `push` pushes as LEB128 at local `off`, and
/// advances `off`.
fn put(f: &mut Func, off: u32, push: impl FnOnce(&mut Func)) {
    f.get(off);
    push(f);
    f.helper(Helper::LebPut);
    f.set(off);
}

/// Copies `n` bytes (local `n`) between the heap at `heap_at` (pushed by
/// `at`) and the buffer at local `off`, in the direction `out` says, then
/// advances `off`.
fn copy(f: &mut Func, off: u32, n: u32, out: bool, at: impl FnOnce(&mut Func)) {
    if out {
        f.get(off);
        f.get(n);
        f.op(I::I32Add);
        f.helper(Helper::Fit);
        f.get(off);
        at(f);
        f.get(n);
        f.push(crate::bulk::copy(HEAP, BUF));
    } else {
        at(f);
        f.get(off);
        f.get(n);
        f.push(crate::bulk::copy(BUF, HEAP));
    }
    f.get(off);
    f.get(n);
    f.op(I::I32Add);
    f.set(off);
}

/// Calls `b`'s encoder at local `off` over the values `get` pushes, and
/// advances `off`.
fn enc_call(f: &mut Func, off: u32, b: &LTy, get: impl FnOnce(&mut Func)) {
    if b.is_empty() {
        return;
    }
    f.get(off);
    get(f);
    f.helper(Helper::Enc(b.clone()));
    f.set(off);
}

/// Calls `b`'s decoder at local `off`, advances `off`, and stores the
/// values in fresh locals, which it returns.
fn dec_into(f: &mut Func, off: u32, b: &LTy) -> Vec<u32> {
    if b.is_empty() {
        return Vec::new();
    }
    f.get(off);
    f.helper(Helper::Dec(b.clone()));
    f.set(off);
    let ls: Vec<u32> = b.vals().into_iter().map(|v| f.local(v)).collect();
    for l in ls.iter().rev() {
        f.set(*l);
    }
    ls
}

/// A value whose one counted address is its first, found through its
/// block (a string's buffer, a box).
const ADDRESS: crate::rt::Counted = crate::rt::Counted::Address {
    index: 0,
    known: false,
};

/// One count less on the values in locals `ls`, laid out with counted
/// references at `walk`, when the program counts.
fn release(f: &mut Func, m: &Module, ls: &[u32], counted: &crate::rt::Counted) {
    counted.emit(f, m, &|f, k| f.get(ls[k as usize]), false);
}

/// [`Helper::Enc`]: the encoder of `b`, `(off, values...) -> off'`.
/// Its value's type was built for this direction (`of`), so a codec
/// value has its encoder and no handle is in it.
pub fn enc(b: &LTy, m: &Module) -> Func {
    let mut params = vec![Val::I32];
    params.extend(b.vals());
    let mut f = m.func("rt:enc", params, vec![Val::I32]);
    enc_body(&mut f, b, m);
    f
}

/// [`enc`]'s body for `b`; a named type's is its definition's.
fn enc_body(f: &mut Func, b: &LTy, m: &Module) {
    // ruled out: module.boundary.not-safe.error (hd_check header::boundary)
    // rejects a trait value passed to the host, and `never` anywhere but a
    // host method's whole result, so no encoder meets a handle or `never`.
    debug_assert!(
        !matches!(b, LTy::Handle(_) | LTy::Never(_)),
        "an encoder of a host handle or of `never`"
    );
    match b {
        LTy::Void | LTy::Handle(_) | LTy::Never(_) => {}
        LTy::Int { bits, signed } => {
            let x = f.local(Val::I64);
            f.get(1);
            if *bits <= 32 {
                f.op(if *signed {
                    I::I64ExtendI32S
                } else {
                    I::I64ExtendI32U
                });
            }
            f.set(x);
            put(f, 0, |f| {
                f.get(x);
                if *signed {
                    f.op(I::I64Const(1));
                    f.op(I::I64Shl);
                    f.get(x);
                    f.op(I::I64Const(63));
                    f.op(I::I64ShrS);
                    f.op(I::I64Xor);
                }
            });
        }
        LTy::Char => put(f, 0, |f| {
            f.get(1);
            f.op(I::I64ExtendI32U);
        }),
        LTy::F32 | LTy::F64 => {
            let n = if *b == LTy::F64 { 8 } else { 4 };
            f.get(0);
            f.add(n);
            f.helper(Helper::Fit);
            f.get(0);
            f.get(1);
            f.op(if n == 8 {
                I::F64Store(mem(BUF, 0, 0))
            } else {
                I::F32Store(mem(BUF, 0, 0))
            });
            f.bump(0, n);
        }
        LTy::Str => {
            put(f, 0, |f| {
                f.get(2);
                f.op(I::I64ExtendI32U);
            });
            copy(f, 0, 2, true, |f| f.get(1));
        }
        LTy::Bytes => {
            let (buf, n) = (1, f.local(Val::I32));
            f.get(buf);
            f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
            f.set(n);
            put(f, 0, |f| {
                f.get(n);
                f.op(I::I64ExtendI32U);
            });
            copy(f, 0, n, true, |f| {
                f.get(buf);
                f.u32(LIST_ELEMS);
                f.op(I::I32Add);
            });
        }
        LTy::List(l) => {
            let [at, n, i] = f.locals([Val::I32, Val::I32, Val::I32]);
            f.get(1);
            f.set(at);
            f.get(at);
            f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
            f.set(n);
            put(f, 0, |f| {
                f.get(n);
                f.op(I::I64ExtendI32U);
            });
            f.get(at);
            f.u32(LIST_ELEMS);
            f.op(I::I32Add);
            f.set(at);
            f.while_lt(i, n, |f| {
                enc_call(f, 0, &l.ty, |f| {
                    f.push_leaves(at, &l.elem.leaves);
                });
                f.get(at);
                f.u32(l.elem.size);
                f.op(I::I32Add);
                f.set(at);
            });
        }
        LTy::Record(fields) => {
            let mut params = 1..;
            for fb in fields {
                let own: Vec<u32> = params.by_ref().take(fb.vals().len()).collect();
                enc_call(f, 0, fb, |f| {
                    for k in own {
                        f.get(k);
                    }
                });
            }
        }
        LTy::Map(mp) => {
            let t = f.local(Val::I32);
            f.get(1);
            f.set(t);
            put(f, 0, |f| {
                f.get(t);
                f.op(I::I32Load(mem(HEAP, crate::map::LIVE, 2)));
                f.op(I::I64ExtendI32U);
            });
            let (key, val) = mp.entry.leaves.split_at(mp.entry.keys);
            crate::map::each_entry(f, t, mp.entry.size, &|f, at| {
                for (ty, leaves) in [(&mp.key, key), (&mp.val, val)] {
                    enc_call(f, 0, ty, |f| {
                        f.push_leaves(at, leaves);
                    });
                }
            });
        }
        LTy::Enum(e) => {
            let flat = &e.layout;
            // The host format is the variant's index (`read_discr`), then
            // its payload, under a test of the discriminant cell.
            put(f, 0, |f| {
                layout::read_discr(f, flat.disc, &|f, k| f.get(1 + k));
                f.op(I::I64ExtendI32U);
            });
            for (v, fields) in (0u32..).zip(&e.variants) {
                if fields.iter().all(|fb| fb.vals().is_empty()) {
                    continue;
                }
                let test = match flat.test(v) {
                    layout::Test::Const(false) | layout::Test::Read(_, layout::Is::Never) => {
                        continue;
                    }
                    layout::Test::Const(true) => false,
                    layout::Test::Read(d, is) => {
                        f.get(1 + d.value);
                        for op in is.ops() {
                            f.op(op);
                        }
                        f.op(I::If(BlockType::Empty));
                        true
                    }
                };
                for (fi, fb) in fields.iter().enumerate() {
                    enc_call(f, 0, fb, |f| {
                        for &k in &flat.positions[v as usize][fi] {
                            f.get(1 + k);
                        }
                    });
                }
                if test {
                    f.op(I::End);
                }
            }
        }
        LTy::Codec(c) => {
            let text = [f.local(Val::I32), f.local(Val::I32)];
            let [base, at] = f.locals([Val::I32, Val::I32]);
            f.get(base);
            f.op(I::I64Const(0));
            f.op(I::I64Store(mem(HEAP, 0, 3)));
            f.get(base);
            f.u32(crate::module::HEADER);
            f.op(I::I32Add);
            f.set(at);
            f.store_locals(at, &c.leaves, 1..);
            f.get(at);
            f.call(Sym::Inst(c.codec));
            f.set(text[1]);
            f.set(text[0]);
            enc_call(f, 0, &LTy::Str, |f| {
                f.get(text[0]);
                f.get(text[1]);
            });
            release(f, m, &text, &ADDRESS);
            crate::wide::locals_frame(
                f,
                base,
                (crate::module::HEADER + c.size).next_multiple_of(8),
            );
        }
        LTy::Object(o) => {
            // The count word, marked while the object is on the path.
            let count = f.local(Val::I32);
            if o.tracked {
                f.get(1);
                f.u32(crate::module::HEADER);
                f.op(I::I32Sub);
                f.set(count);
                f.get(count);
                f.op(I::I32Load(mem(HEAP, 0, 2)));
                f.u32(ON_PATH);
                f.op(I::I32And);
                f.op(I::If(BlockType::Empty));
                f.helper(Helper::Panic(
                    "boundary-cycle: a value reaches itself".into(),
                ));
                f.op(I::End);
                on_path(f, count, I::I32Add);
            }
            enc_call(f, 0, &o.ty, |f| {
                f.push_leaves(1, &o.elem.leaves);
            });
            if o.tracked {
                on_path(f, count, I::I32Sub);
            }
        }
        LTy::Named(n) => return enc_body(f, m.named_codecs.def(n.id), m),
        LTy::Seq(q) => enc_seq(f, q),
        LTy::Table(t) => enc_table(f, t, m),
    }
    f.get(0);
}

/// Puts a zero header at local `base` plus `from`, as an object's that no
/// reference counts, then the values in locals `ls` of `held` after it:
/// the frame slot the codec lends to std as `&C`. Returns the local that
/// holds the slot's address.
fn hold(
    f: &mut Func,
    base: u32,
    from: u32,
    held: &LHeld,
    ls: impl IntoIterator<Item = u32>,
) -> u32 {
    let at = f.local(Val::I32);
    f.get(base);
    f.op(I::I64Const(0));
    f.op(I::I64Store(mem(HEAP, u64::from(from), 3)));
    f.get(base);
    f.u32(from + crate::module::HEADER);
    f.op(I::I32Add);
    f.set(at);
    f.store_locals(at, &held.leaves, ls);
    at
}

/// A frame slot's bytes for `held`, header included, in 8-byte steps.
fn slot(held: &LHeld) -> u32 {
    (crate::module::HEADER + held.size).next_multiple_of(8)
}

/// Fresh locals for `vals`, set from the values on the stack.
fn take(f: &mut Func, vals: &[Val]) -> Vec<u32> {
    let ls: Vec<u32> = vals.iter().map(|&v| f.local(v)).collect();
    for l in ls.iter().rev() {
        f.set(*l);
    }
    ls
}

/// [`enc_body`] of a sequence: its count, then its elements read in
/// place from `span_base()`, or its bytes in one copy. Cost: two calls,
/// then one encoder call per element (none for bytes).
/// The body of a collection codec whose instances `hd_mono` did not
/// record: it traps. ruled out: `note_collection` records a sequence's
/// span and a map's walk for every value leaving hd, and their builders
/// for every value entering it, so no codec reaches this.
fn unrecorded(f: &mut Func) {
    debug_assert!(false, "a collection codec without its instances");
    f.op(I::Unreachable);
}

fn enc_seq(f: &mut Func, q: &LSeq) {
    // ruled out: hd_mono's note_collection records `span_base` and
    // `span_len` for every sequence a value leaving hd reaches.
    let Some([base, len]) = q.span else {
        return unrecorded(f);
    };
    let [frame, p, n] = f.locals([Val::I32, Val::I32, Val::I32]);
    let at = hold(f, frame, 0, &q.held, 1..);
    f.get(at);
    f.call(Sym::Inst(base));
    f.set(p);
    f.get(at);
    f.call(Sym::Inst(len));
    f.set(n);
    put(f, 0, |f| {
        f.get(n);
        f.op(I::I64ExtendI32U);
    });
    match &q.ty {
        None => copy(f, 0, n, true, |f| f.get(p)),
        Some(ty) => {
            let i = f.local(Val::I32);
            f.while_lt(i, n, |f| {
                enc_call(f, 0, ty, |f| f.push_leaves(p, &q.leaves));
                f.get(p);
                f.u32(q.size);
                f.op(I::I32Add);
                f.set(p);
            });
        }
    }
    crate::wide::locals_frame(f, frame, slot(&q.held));
}

/// [`enc_body`] of a map: its entry count from its cursor's `len()`, then
/// each entry `next()` yields, its key and the value it lends. Cost: three
/// calls, then one `next` and two encoder calls per entry.
fn enc_table(f: &mut Func, t: &LTable, m: &Module) {
    // ruled out: hd_mono's note_collection records the walk for every map
    // a value leaving hd reaches.
    let Some(w) = &t.walk else {
        return unrecorded(f);
    };
    let [iter, len, next] = w.calls;
    let [frame, n] = f.locals([Val::I32, Val::I32]);
    let at = hold(f, frame, 0, &t.held, 1..);
    f.get(at);
    f.call(Sym::Inst(iter));
    let cursor = take(f, &w.cursor.vals);
    let cur = hold(f, frame, slot(&t.held), &w.cursor, cursor);
    f.get(cur);
    f.call(Sym::Inst(len));
    f.set(n);
    put(f, 0, |f| {
        f.get(n);
        f.op(I::I64ExtendI32U);
    });
    f.op(I::Block(BlockType::Empty));
    f.op(I::Loop(BlockType::Empty));
    f.get(cur);
    f.call(Sym::Inst(next));
    let item = take(f, &w.next.mem.vals());
    match w.next.test(w.some) {
        layout::Test::Read(d, is) => {
            f.get(item[d.value as usize]);
            for op in is.ops() {
                f.op(op);
            }
            f.op(I::I32Eqz);
            f.op(I::BrIf(1));
        }
        layout::Test::Const(true) => {}
        layout::Test::Const(false) => f.op(I::Br(1)),
    }
    let payload: Vec<u32> = w.next.positions[w.some as usize][0]
        .iter()
        .map(|&k| item[k as usize])
        .collect();
    let (keys, value) = payload.split_at(w.key_vals as usize);
    enc_call(f, 0, &t.key, |f| {
        for &k in keys {
            f.get(k);
        }
    });
    enc_call(f, 0, &t.val, |f| f.push_leaves(value[0], &w.val_leaves));
    release(f, m, keys, &w.key_counted);
    f.op(I::Br(0));
    f.op(I::End);
    f.op(I::End);
    if w.cursor_counted.counts() {
        f.push_leaves(cur, &w.cursor.leaves);
        let spent = take(f, &w.cursor.vals);
        release(f, m, &spent, &w.cursor_counted);
    }
    crate::wide::locals_frame(f, frame, slot(&t.held) + slot(&w.cursor));
}

/// [`dec_body`] of a sequence: the elements decoded into a scratch room,
/// which becomes a run that `literal_extend_run` moves into
/// `literal_with_capacity(n)` (`module.boundary.sequence`). Cost: four
/// calls, then one decoder call per element (one copy for bytes).
fn dec_seq(f: &mut Func, q: &LSeq, m: &Module) {
    // ruled out: hd_mono's note_collection records the build for every
    // sequence a value entering hd reaches.
    let Some(b) = &q.build else {
        return unrecorded(f);
    };
    let [room, run_of_room, with_capacity, extend] = b.calls;
    let [n, room_at, frame] = f.locals([Val::I32, Val::I32, Val::I32]);
    get_len(f, 0);
    f.set(n);
    // Every element takes at least one byte.
    check_room(f, 0, n);
    f.get(n);
    f.u32(q.size);
    f.call(Sym::Inst(room));
    f.set(room_at);
    match &q.ty {
        None => copy(f, 0, n, false, |f| f.get(room_at)),
        Some(ty) => {
            let [at, i] = f.locals([Val::I32, Val::I32]);
            f.get(room_at);
            f.set(at);
            f.while_lt(i, n, |f| {
                let vals = dec_into(f, 0, ty);
                f.store_locals(at, &q.leaves, vals.iter().copied());
                f.get(at);
                f.u32(q.size);
                f.op(I::I32Add);
                f.set(at);
            });
        }
    }
    f.get(room_at);
    f.get(n);
    f.call(Sym::Inst(run_of_room));
    let run = take(f, &b.run);
    f.get(n);
    f.call(Sym::Inst(with_capacity));
    let made = take(f, &q.held.vals);
    let at = hold(f, frame, 0, &q.held, made);
    f.get(at);
    for &l in &run {
        f.get(l);
    }
    f.call(Sym::Inst(extend));
    release(f, m, &run, &b.left);
    f.push_leaves(at, &q.held.leaves);
    crate::wide::locals_frame(f, frame, slot(&q.held));
}

/// [`dec_body`] of a map: `literal_with_capacity(n)`, then one
/// `literal_insert` per decoded entry, so a repeated key's later value
/// wins (`module.boundary.map-decode`). Cost: one call, then one decoder
/// call per key and value and one insert per entry.
fn dec_table(f: &mut Func, t: &LTable, m: &Module) {
    // ruled out: hd_mono's note_collection records the build for every
    // map a value entering hd reaches.
    let Some(b) = &t.build else {
        return unrecorded(f);
    };
    let [with_capacity, insert] = b.calls;
    let [n, i, frame] = f.locals([Val::I32, Val::I32, Val::I32]);
    get_len(f, 0);
    f.set(n);
    // Every entry takes at least one byte.
    check_room(f, 0, n);
    f.get(n);
    f.call(Sym::Inst(with_capacity));
    let made = take(f, &t.held.vals);
    let at = hold(f, frame, 0, &t.held, made);
    f.while_lt(i, n, |f| {
        let key = dec_into(f, 0, &t.key);
        let val = dec_into(f, 0, &t.val);
        f.get(at);
        for &l in key.iter().chain(&val) {
            f.get(l);
        }
        f.call(Sym::Inst(insert));
        release(f, m, &key, &b.left[0]);
        release(f, m, &val, &b.left[1]);
    });
    f.push_leaves(at, &t.held.leaves);
    crate::wide::locals_frame(f, frame, slot(&t.held));
}

/// Adds [`ON_PATH`] to the count word at local `count`, or takes it off,
/// by `op`.
fn on_path(f: &mut Func, count: u32, op: I) {
    f.get(count);
    f.get(count);
    f.op(I::I32Load(mem(HEAP, 0, 2)));
    f.u32(ON_PATH);
    f.op(op);
    f.op(I::I32Store(mem(HEAP, 0, 2)));
}

/// [`Helper::Dec`]: the decoder of `b`, `(off) -> (values..., off')`.
/// Its value's type was built for this direction (`of`), so a codec
/// value has its decoder, and a list is built only when the program links
/// std's allocator.
pub fn dec(b: &LTy, m: &mut Module) -> Func {
    let mut results = b.vals();
    results.push(Val::I32);
    let mut f = m.func("rt:dec", vec![Val::I32], results);
    dec_body(&mut f, b, m);
    f
}

/// [`dec`]'s body for `b`; a named type's is its definition's.
fn dec_body(f: &mut Func, b: &LTy, m: &mut Module) {
    match b {
        LTy::Void => {}
        // A host that answers a call that never returns broke its contract
        // (`module.boundary.never-result`).
        LTy::Never(label) => {
            // The panic's call ends with `unreachable` (`Func::helper`).
            f.helper(Helper::Panic(format!(
                "host-contract: {label} answered, but it never returns"
            )));
            return;
        }
        LTy::Int { bits, signed } => {
            let x = f.local(Val::I64);
            f.get(0);
            f.helper(Helper::LebGet);
            f.set(0);
            f.set(x);
            if *signed {
                f.get(x);
                f.op(I::I64Const(1));
                f.op(I::I64ShrU);
                f.op(I::I64Const(0));
                f.get(x);
                f.op(I::I64Const(1));
                f.op(I::I64And);
                f.op(I::I64Sub);
                f.op(I::I64Xor);
                f.set(x);
            }
            if *bits < 64 {
                let rest = i64::from(64 - *bits);
                f.get(x);
                if *signed {
                    f.op(I::I64Const(rest));
                    f.op(I::I64Shl);
                    f.op(I::I64Const(rest));
                    f.op(I::I64ShrS);
                    f.get(x);
                    f.op(I::I64Ne);
                } else {
                    f.op(I::I64Const(i64::from(*bits)));
                    f.op(I::I64ShrU);
                    f.op(I::I64Const(0));
                    f.op(I::I64Ne);
                }
                f.op(I::If(BlockType::Empty));
                f.helper(Helper::Panic(
                    "host-contract: a host result is out of range".into(),
                ));
                f.op(I::End);
            }
            f.get(x);
            if *bits <= 32 {
                f.op(I::I32WrapI64);
            }
        }
        LTy::Char => {
            let scalar = f.local(Val::I64);
            f.get(0);
            f.helper(Helper::LebGet);
            f.set(0);
            f.set(scalar);
            // module.profile.host-result.char: reject values above Unicode's
            // maximum or in its surrogate gap, before any i32 narrowing.
            f.get(scalar);
            f.op(I::I64Const(0x10_ffff));
            f.op(I::I64GtU);
            f.get(scalar);
            f.op(I::I64Const(0xd800));
            f.op(I::I64Sub);
            f.op(I::I64Const(0x7ff));
            f.op(I::I64LeU);
            f.op(I::I32Or);
            f.op(I::If(BlockType::Empty));
            f.helper(Helper::Panic(
                "host-contract: a host character result is not a Unicode scalar".into(),
            ));
            f.op(I::End);
            f.get(scalar);
            f.op(I::I32WrapI64);
        }
        LTy::F32 | LTy::F64 => {
            let n = if *b == LTy::F64 { 8 } else { 4 };
            let size = f.local(Val::I32);
            f.i32(n);
            f.set(size);
            check_room(f, 0, size);
            f.get(0);
            f.op(if n == 8 {
                I::F64Load(mem(BUF, 0, 0))
            } else {
                I::F32Load(mem(BUF, 0, 0))
            });
            f.bump(0, n);
        }
        LTy::Str => {
            let [n, s] = f.locals([Val::I32, Val::I32]);
            get_len(f, 0);
            f.set(n);
            check_room(f, 0, n);
            // Every empty string is the one static view (§23.7).
            f.u32(EMPTY);
            f.set(s);
            f.get(n);
            f.op(I::If(BlockType::Empty));
            f.get(n);
            f.helper(Helper::Str);
            f.set(s);
            copy(f, 0, n, false, |f| f.get(s));
            f.op(I::End);
            f.get(s);
            f.get(n);
        }
        LTy::Bytes => {
            let [n, buf] = f.locals([Val::I32, Val::I32]);
            get_len(f, 0);
            f.set(n);
            check_room(f, 0, n);
            f.get(n);
            f.helper(Helper::ListBuf { elem: byte_elem() });
            f.set(buf);
            f.get(buf);
            f.get(n);
            f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
            copy(f, 0, n, false, |f| {
                f.get(buf);
                f.u32(LIST_ELEMS);
                f.op(I::I32Add);
            });
            f.get(buf);
        }
        LTy::List(l) => {
            let [n, buf, at, i] = f.locals([Val::I32, Val::I32, Val::I32, Val::I32]);
            get_len(f, 0);
            f.set(n);
            // Every element takes at least one byte.
            check_room(f, 0, n);
            f.get(n);
            f.helper(Helper::ListBuf {
                elem: l.elem.clone(),
            });
            f.set(buf);
            f.get(buf);
            f.u32(LIST_ELEMS);
            f.op(I::I32Add);
            f.set(at);
            f.op(I::Block(BlockType::Empty));
            f.op(I::Loop(BlockType::Empty));
            f.get(i);
            f.get(n);
            f.op(I::I32GeU);
            f.op(I::BrIf(1));
            let vals = dec_into(f, 0, &l.ty);
            f.store_locals(at, &l.elem.leaves, vals.iter().copied());
            // The buffer's length counts the element only once it is
            // stored, so its glue never releases an unwritten one.
            f.get(buf);
            f.bump(i, 1);
            f.get(i);
            f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
            f.get(at);
            f.u32(l.elem.size);
            f.op(I::I32Add);
            f.set(at);
            f.op(I::Br(0));
            f.op(I::End);
            f.op(I::End);
            f.get(buf);
        }
        LTy::Map(mp) => dec_map(f, mp),
        LTy::Object(o) => {
            // The referent's values, each with its count, move into a new
            // object, as `box` makes one (`emit::value`'s `object_parts`).
            let vals = dec_into(f, 0, &o.ty);
            let obj = f.local(Val::I32);
            f.u32(o.elem.size);
            let glue = o.elem.counted.counts().then(|| {
                Sym::Helper(Helper::DropParts {
                    leaves: o.elem.leaves.clone(),
                    parts: vec![(0, o.elem.counted.clone())],
                })
            });
            let cyclic = o.elem.cyclic && glue.is_some();
            crate::rt::push_desc_recursive(f, glue, o.elem.cyclic, o.recursive);
            if m.runtime.checked.is_none()
                && o.elem
                    .size
                    .checked_add(crate::module::HEADER)
                    .is_some_and(|n| n <= 2048)
            {
                f.helper(crate::rt::new_helper(m, Some(o.elem.size), cyclic));
            } else {
                f.helper(crate::rt::new_helper(m, None, cyclic));
            }
            f.set(obj);
            f.store_locals(obj, &o.elem.leaves, vals.iter().copied());
            f.get(obj);
        }
        LTy::Record(fields) => {
            let mut all = Vec::new();
            for fb in fields {
                all.extend(dec_into(f, 0, fb));
            }
            for l in all {
                f.get(l);
            }
        }
        LTy::Enum(e) => {
            let flat = &e.layout;
            let tag = f.local(Val::I32);
            let res: Vec<u32> = flat.mem.leaves.iter().map(|l| f.local(l.val)).collect();
            get_len(f, 0);
            f.set(tag);
            f.get(tag);
            f.i32(i32::try_from(e.variants.len()).expect("variants"));
            f.op(I::I32GeU);
            f.op(I::If(BlockType::Empty));
            malformed(f);
            f.op(I::End);
            // A tag is the index itself, set once; a variant whose values
            // are then all set or zero needs no more. Any other builds its
            // values (`write_discr` and its payload) under a test of the
            // index; a value it leaves zero stays zero, as its local starts.
            let tag_value = flat
                .cell()
                .filter(|d| d.enc == layout::Enc::Direct)
                .map(|d| d.value as usize);
            if let Some(k) = tag_value {
                f.get(tag);
                f.set(res[k]);
            }
            for (v, fields) in (0u32..).zip(&e.variants) {
                let values = layout::variant_steps(flat, v);
                let built = |c: usize| values[c].is_some() && tag_value != Some(c);
                if !(0..values.len()).any(built) {
                    continue;
                }
                f.get(tag);
                f.u32(v);
                f.op(I::I32Eq);
                f.op(I::If(BlockType::Empty));
                let ls: Vec<Vec<u32>> = fields.iter().map(|fb| dec_into(f, 0, fb)).collect();
                let leaf = |f: &mut Func, fi: usize, k: usize| f.get(ls[fi][k]);
                for (c, (steps, r)) in values.iter().zip(&res).enumerate() {
                    if let Some(steps) = steps
                        && built(c)
                    {
                        layout::run_steps(f, steps, &leaf);
                        f.set(*r);
                    }
                }
                f.op(I::End);
            }
            for r in res {
                f.get(r);
            }
        }
        LTy::Handle(h) => {
            let number = f.local(Val::I32);
            get_len(f, 0);
            f.set(number);
            wrap_handle(f, m, h, number);
        }
        LTy::Codec(c) => {
            // The decoded string's count goes to the codec, which owns its
            // argument (`layout::Pass`); a value that does not deserialize
            // is its `host-contract` panic (`module.boundary.deserialize.exact`).
            let text = dec_into(f, 0, &LTy::Str);
            for l in text {
                f.get(l);
            }
            f.call(Sym::Inst(c.codec));
        }
        LTy::Named(n) => {
            let def = m.named_codecs.def(n.id).clone();
            return dec_body(f, &def, m);
        }
        LTy::Seq(q) => dec_seq(f, q, m),
        LTy::Table(t) => dec_table(f, t, m),
    }
    f.get(0);
}

/// Puts the handle `number` (a local) behind its trait value: a box of its
/// own holding the number, whose last release drops the host's binding
/// (never an I/O resource), beside the handle trait's vtable, and through
/// its `host_provider` wrapper. Pushes the trait value's
/// two values. A decoded handle and a C provider's returned one share it.
fn wrap_handle(f: &mut Func, m: &Module, h: &LHandle, number: u32) {
    let data = f.local(Val::I32);
    // The number owns one host binding. Aliases count this box;
    // its last release drops the binding, never an I/O resource.
    f.i32(4);
    crate::rt::push_desc(
        f,
        h.release.as_ref().map(|module| {
            Sym::Helper(Helper::PackageHandleRelease {
                module: module.clone(),
            })
        }),
        false,
    );
    f.helper(Helper::New);
    f.set(data);
    f.get(data);
    f.get(number);
    f.op(I::I32Store(mem(HEAP, 0, 2)));
    f.get(data);
    f.push(Ins::VTable(h.vtable));
    // The reference arrives with a count of its own; the box's first
    // goes. `wrap` owns its argument (`layout::Pass`), so it takes a
    // count of the box of its own.
    own_arg(f, m, &[Val::I32], &ADDRESS, &|f| f.get(data));
    f.call(Sym::Inst(h.wrap));
    release(f, m, &[data], &ADDRESS);
}

/// [`dec_body`] of a map: its count, then each entry put into a table
/// sized for them all, so no put grows it. Each key hashes and probes
/// through the operations collection chose, so a repeated key's later
/// value replaces the earlier one in its place, as in a literal
/// (`module.boundary.map-decode`, `expr.map.duplicate.last`).
///
/// Cost: one hash, one probe and one put per entry; the table is
/// allocated once.
fn dec_map(f: &mut Func, mp: &LMap) {
    let e = &mp.entry;
    let [n, t, cap, i, h, probe] =
        f.locals([Val::I32, Val::I32, Val::I32, Val::I32, Val::I32, Val::I32]);
    get_len(f, 0);
    f.set(n);
    // Every entry takes at least one byte.
    check_room(f, 0, n);
    // The capacity: the least power of two of at least `n` entries, and
    // at least 4, as a literal's (`1 << (32 - clz(n - 1))`; Wasm shifts
    // by the count mod 32, so 0 and 1 entries give 1).
    f.i32(1);
    f.i32(32);
    f.get(n);
    f.sub(1);
    f.op(I::I32Clz);
    f.op(I::I32Sub);
    f.op(I::I32Shl);
    f.set(cap);
    f.get(cap);
    f.i32(4);
    f.get(cap);
    f.i32(4);
    f.op(I::I32GtU);
    f.op(I::Select);
    f.helper(Helper::MapSeed);
    f.helper(Helper::MapTable { entry: e.clone() });
    f.set(t);
    f.while_lt(i, n, |f| {
        let key = dec_into(f, 0, &mp.key);
        let val = dec_into(f, 0, &mp.val);
        for l in &key {
            f.get(*l);
        }
        f.get(t);
        f.op(I::I64Load(mem(HEAP, crate::map::SEED, 3)));
        f.helper(Helper::MapHash {
            key: e.key_vals(),
            ops: mp.ops.clone(),
        });
        f.set(h);
        f.get(t);
        f.get(h);
        for l in &key {
            f.get(*l);
        }
        f.helper(Helper::MapFind {
            entry: e.clone(),
            ops: mp.ops.clone(),
        });
        f.set(probe);
        // The table takes the key's and the value's counts as they stand.
        f.get(t);
        f.get(h);
        f.get(probe);
        for l in key.iter().chain(&val) {
            f.get(*l);
        }
        f.helper(Helper::MapPut { entry: e.clone() });
        f.set(t);
    });
    f.get(t);
}

/// The element of a `List[u8]`.
fn byte_elem() -> Elem {
    Elem {
        size: 1,
        leaves: vec![Leaf {
            offset: 0,
            val: Val::I32,
            bytes: 1,
            signed: false,
        }],
        counted: crate::rt::Counted::None,
        parts: Vec::new(),
        cyclic: false,
        leaf: false,
    }
}

/// Length-delimited full nominal identity, independent of dependency aliases.
/// Role separates a default provider from a returned handle of the same trait.
#[must_use]
pub fn package_module(identity: &hd_host_abi::schema::Identity, handle: bool) -> String {
    let mut h = hd_base::StableHasher::new("package-host-wire");
    h.u32(hd_host_abi::schema::VERSION);
    h.str(&identity.package);
    h.str(&identity.version);
    h.str(&identity.trait_path);
    h.u8(u8::from(handle));
    format!("hd:pkg:{:032x}", h.finish().0)
}

/// Records a package host interface once per module ([`Module::edit`]).
pub fn record_package_interface(m: &mut Module, interface: hd_host_abi::schema::Interface) {
    m.edit(crate::module::Edit::PackageInterface(interface));
}

/// [`record_package_interface`]'s write. Its module names its trait's
/// identity and role (`package_module`), and the trait, its called
/// methods and their signatures decide the rest, so a second record of
/// one module is the same interface.
pub(crate) fn add_package_interface(m: &mut Module, interface: hd_host_abi::schema::Interface) {
    #[cfg(feature = "testing")]
    {
        m.package_interface_probes += 1;
    }
    match m.package_interface_at.entry(interface.module.clone()) {
        hd_base::hash::hash_map::Entry::Occupied(entry) => {
            // ruled out: rt::profile_vtable records a provider's interface
            // once per key, and `handle_vtable` a handle's once per trait,
            // each from the trait's own declaration.
            debug_assert!(
                m.package_contract.interfaces[*entry.get()] == interface,
                "two package host interfaces for one module"
            );
        }
        hd_base::hash::hash_map::Entry::Vacant(entry) => {
            entry.insert(m.package_contract.interfaces.len());
            m.package_contract.interfaces.push(interface);
        }
    }
}

/// The wire name of method `name` of `owner`, a supertrait of the package
/// host trait `target` or `target` itself: its own name, or an inherited
/// one qualified by its trait's package identity.
pub fn package_wire_name(input: &Input<'_>, target: DefId, owner: DefId, name: &str) -> String {
    if target == owner {
        return name.to_owned();
    }
    let identity = (input.package_trait)(owner);
    // ruled out: hd_command's dependency resolution (disk.rs `dependencies`)
    // gives each package of a build its `HostPackage`, and hd_driver's
    // `package_trait_identity` gives std's traits the ABI identity, so a
    // package host's supertrait has an identity.
    debug_assert!(
        identity.is_some(),
        "a supertrait without a package identity"
    );
    match identity {
        Some(id) => format!("{}@{}/{}::{name}", id.package, id.version, id.trait_path),
        None => format!("{}::{name}", (input.path)(owner).replace('/', ".")),
    }
}

pub fn package_method(
    input: &Input<'_>,
    method: DefId,
    target: DefId,
    owner: DefId,
    arguments: Option<TyList>,
) -> StageResult<hd_host_abi::schema::Method> {
    let (params, ret) = signature(input.pool, input.env, method, arguments);
    let parameter_names = input.env.parameter_names(method).unwrap_or_default();
    let path = (input.path)(method);
    Ok(hd_host_abi::schema::Method {
        name: package_wire_name(
            input,
            target,
            owner,
            path.rsplit(['.', '/']).next().unwrap_or(""),
        ),
        member: path.rsplit(['.', '/']).next().unwrap_or("").to_owned(),
        params: params
            .into_iter()
            .enumerate()
            .map(|(index, t)| {
                Ok(hd_host_abi::schema::Field {
                    name: parameter_names
                        .get(index + 1)
                        .cloned()
                        .unwrap_or_else(|| "_".into()),
                    value: package_value(input, t, &mut Binders::new())?,
                })
            })
            .collect::<StageResult<_>>()?,
        result: if never(input, ret) {
            hd_host_abi::schema::Value::Never
        } else {
            package_value(input, ret, &mut Binders::new())?
        },
        suspends: input.env.suspends(method),
    })
}

/// The package schema of `t`. A struct or enum that one of its parts
/// reaches again is recursive: it is a `Rec` binder, numbered on `path`,
/// and the part a `Ref` to it (#1550). Cost: one scan of the path of
/// nominal types being built per nominal type reached.
fn package_value(
    input: &Input<'_>,
    t: Ty,
    path: &mut Binders,
) -> StageResult<hd_host_abi::schema::Value> {
    use hd_host_abi::schema::Value;
    let (pool, env) = (input.pool, input.env);
    let s = layout::strip_newtype(pool, env, t);
    // A sequence or a map crosses through its traits, as the builtin
    // `List` and `Map` do (`module.boundary.sequence`,
    // `module.boundary.map-traits`), before the private-field route.
    let collected = &input.collected.boundary;
    if let Some(c) = collected.get(&t).or_else(|| collected.get(&s)) {
        if let Some(seq) = &c.seq {
            let byte =
                pool.get(layout::strip_newtype(pool, env, seq.elem)) == TyData::Prim(Prim::U8);
            return Ok(if byte {
                Value::Bytes
            } else {
                Value::List(Box::new(package_value(input, seq.elem, path)?))
            });
        }
        if let Some(table) = &c.table {
            return Ok(Value::Map(
                Box::new(package_value(input, table.key, path)?),
                Box::new(package_value(input, table.value, path)?),
            ));
        }
    }
    if let Some((def, _)) = pool.adt(s)
        && env.has_private_field(def)
    {
        return Ok(Value::Json);
    }
    let int = |bits, signed| Value::Int { bits, signed };
    Ok(match pool.get(s) {
        TyData::Prim(p) => match p {
            Prim::Bool => Value::Bool,
            Prim::Char => Value::Char,
            Prim::I8 => int(8, true),
            Prim::I16 => int(16, true),
            Prim::I32 => int(32, true),
            Prim::I64 => int(64, true),
            Prim::U8 => int(8, false),
            Prim::U16 => int(16, false),
            Prim::U32 | Prim::Usize => int(32, false),
            Prim::U64 => int(64, false),
            Prim::F32 => Value::F32,
            Prim::F64 => Value::F64,
            Prim::String => Value::String,
        },
        TyData::Adt(AdtId::Product { .. }, _) => {
            let ts = layout::tuple_members(pool, s)
                .into_iter()
                .map(|t| package_value(input, t, path))
                .collect::<StageResult<Vec<_>>>()?;
            if ts.is_empty() {
                Value::Void
            } else {
                Value::Tuple(ts)
            }
        }
        TyData::Adt(..) if let Some(inner) = pool.sole_arg(t, env.option()) => {
            Value::Option(Box::new(package_value(input, inner, path)?))
        }
        TyData::Adt(AdtId::Declared(def), args)
            if env.std_kind(def) == hd_mono::layout::StdKind::List =>
        {
            let items = pool.list_items(args);
            debug_assert_eq!(items.len(), 1, "ruled out: `List` has one element type");
            let elem = items[0];
            if pool.get(layout::strip_newtype(pool, env, elem)) == TyData::Prim(Prim::U8) {
                Value::Bytes
            } else {
                Value::List(Box::new(package_value(input, elem, path)?))
            }
        }
        TyData::Adt(AdtId::Declared(def), args)
            if env.std_kind(def) == hd_mono::layout::StdKind::Map =>
        {
            let items = pool.list_items(args);
            debug_assert_eq!(
                items.len(),
                2,
                "ruled out: `Map` has a key and a value type"
            );
            Value::Map(
                Box::new(package_value(input, items[0], path)?),
                Box::new(package_value(input, items[1], path)?),
            )
        }
        TyData::Adt(def, args) => {
            if def.get().is_none() {
                return package_data(input, def, args, path);
            }
            if let Some(at) = path.iter().position(|(t, _)| *t == s) {
                // Each binder on the path has its own number: the count
                // of binders before it.
                let next = path.iter().map(|(_, id)| u32::from(id.is_some())).sum();
                let id = *path[at].1.get_or_insert(next);
                return Ok(Value::Ref(id));
            }
            path.push((s, None));
            let built = package_data(input, def, args, path);
            // The entry pushed above, with its number if a part reached it.
            let id = path.pop().and_then(|(_, id)| id);
            let built = built?;
            return Ok(match id {
                Some(id) => Value::Rec(id, Box::new(built)),
                None => built,
            });
        }
        // A reference crosses as its referent: a counted one as its tree
        // (`module.boundary.tree`), a returned trait value reference as its
        // handle.
        TyData::Ref { inner, .. } => return package_value(input, inner, path),
        TyData::TraitValue { def, args, .. } => {
            // ruled out: module.host.package.not-generic (hd_check
            // header::boundary) rejects a returned handle trait with type
            // parameters.
            debug_assert_eq!(args, TyList::EMPTY, "a generic package host handle trait");
            let identity = (input.package_trait)(def).expect(
                "ruled out: module.boundary.not-safe.error (hd_check header::boundary) rejects \
                 a package host's returned trait value without a package identity",
            );
            Value::Handle(package_module(&identity, true))
        }

        // ruled out: `package_method` takes a whole `never` result first,
        // and module.boundary.not-safe.error (hd_check
        // header::crossing_fault) rejects `never` anywhere else, a
        // function and a provider context (`module.boundary.rows`);
        // `signature` and `subst` leave no parameter, projection or opaque
        // type in a checked host method's signature (module.host.package.no-assoc
        // rejects a host trait's associated type); a bare trait value is no
        // value type; a row is no value type, and checking solves every
        // inference variable.
        TyData::Never
        | TyData::Poison
        | TyData::Fn { .. }
        | TyData::Closure { .. }
        | TyData::Opaque { .. }
        | TyData::Param(_)
        | TyData::Const(_)
        | TyData::Assoc { .. }
        | TyData::Row(_)
        | TyData::Context(_)
        | TyData::Infer(_)
        | TyData::Canon(_) => {
            debug_assert!(false, "{:?} in a package host schema", pool.get(t));
            Value::Void
        }
    })
}

/// [`package_value`]'s struct or enum instance `def[args]`.
///
/// ruled out, for each length check: `hd_driver`'s `enum_variants` and
/// `enum_variant_names`, and its `data_fields` and `data_field_names`,
/// read one declaration, so they agree. A newtype, the one data type with
/// fields but no field names, is its base here (`layout::strip_newtype`).
fn package_data(
    input: &Input<'_>,
    def: AdtId,
    args: TyList,
    path: &mut Binders,
) -> StageResult<hd_host_abi::schema::Value> {
    use hd_host_abi::schema::{Field, Value, Variant};
    let (pool, env) = (input.pool, input.env);
    Ok(
        if let Some(variants) = hd_mono::layout::enum_variants(pool, env, def, args) {
            if def.get() == Some(input.result)
                && variants.len() == 2
                && variants.iter().all(|v| v.len() == 1)
            {
                Value::Result(
                    Box::new(package_value(input, variants[0][0], path)?),
                    Box::new(package_value(input, variants[1][0], path)?),
                )
            } else {
                let names = def.get().map_or_else(
                    || {
                        (0..variants.len())
                            .map(|i| (format!("_{i}"), vec!["0".to_owned()]))
                            .collect()
                    },
                    |def| env.enum_variant_names(def).unwrap_or_default(),
                );
                debug_assert_eq!(names.len(), variants.len(), "an enum's variant names");
                let mut out = Vec::new();
                for ((name, fields), types) in names.into_iter().zip(variants) {
                    debug_assert_eq!(fields.len(), types.len(), "a variant's field names");
                    out.push(Variant {
                        name,
                        fields: fields
                            .into_iter()
                            .zip(types)
                            .map(|(name, ty)| {
                                Ok(Field {
                                    name,
                                    value: package_value(input, ty, path)?,
                                })
                            })
                            .collect::<StageResult<_>>()?,
                    });
                }
                let name = def
                    .get()
                    .map_or_else(String::new, |def| env.source_type_name(def));
                Value::Enum(name, out)
            }
        } else if let AdtId::Declared(def) = def {
            let types = env.data_fields(def).unwrap_or_default();
            let names = env.data_field_names(def).unwrap_or_default();
            debug_assert_eq!(names.len(), types.len(), "a struct's field names");
            Value::Record(
                input.env.source_type_name(def),
                names
                    .into_iter()
                    .zip(types)
                    .map(|(name, ty)| {
                        Ok(Field {
                            name,
                            value: package_value(input, subst(pool, env, def, args, ty), path)?,
                        })
                    })
                    .collect::<StageResult<_>>()?,
            )
        } else {
            let fields = pool
                .list_items(args)
                .iter()
                .map(|&t| package_value(input, t, path))
                .collect::<StageResult<Vec<_>>>()?;
            if fields.is_empty() {
                Value::Void
            } else {
                Value::Tuple(fields)
            }
        },
    )
}
