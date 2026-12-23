//! The std items the compiler recognizes, resolved once per run.
//!
//! A `DefId` is a path interned in the run's `PathTable`, so a known item's
//! id is fixed by its path alone: it is looked up here exactly once, and
//! every recognition site compares ids instead of rendering a path and
//! matching text. Paths stay text only where text is the output: messages,
//! TIR text, wire encodings and host names.

use hd_base::{DefId, PathId};
use hd_intern::{PathKind, PathTable};
use hd_types::{BoundaryItems, Prim};

/// Shared module spellings for source seeding, runtime roots and textual import hints.
pub const CORE_MODULE: &str = "std.core";
/// `Marker`, `Send` and `Wire` (`module.marker.std`), `Inspectable`,
/// `Structure` and its records, `annotate`, and the call-site decoders.
pub const META_MODULE: &str = "std.meta";
/// `std.remote`, whose language items stubs and dispatchers name.
pub const REMOTE_MODULE: &str = "std.remote";
pub const TASK_MODULE: &str = "std.task";
pub const OPS_MODULE: &str = "std.ops";
pub const TESTING_MODULE: &str = "std.testing";
/// The property engine, a program of std alone whose entry is `step`
/// (`std-testing.runner.engine`).
pub const ENGINE_MODULE: &str = "std.testing.engine";
pub const ENTRY_MODULE: &str = "std.rt.entry";
pub const CHECKED_MODULE: &str = "std.rt.checked";
pub const RUNTIME_MODULE: &str = "std.rt";
pub const FORMAT_MODULE: &str = "std.format";
pub const BYTES_MODULE: &str = "std.rt.bytes";
pub const HASH_RUNTIME_MODULE: &str = "std.rt.hash";
/// The walks a `Send` crossing's `std.rt.unique` calls
/// (`fn.crossing.mode.unique`).
pub const CROSSING_MODULE: &str = "std.rt.crossing";
/// The modules of the collections whose raw buffers std walks, each with
/// its walk; `std.collections` re-exports the types.
/// The module of std's inherent `List` methods.
pub const LIST_MODULE: &str = "std.collections.list";
pub const MAP_MODULE: &str = "std.collections.map";
pub const OPTION_MODULE: &str = "std.option";
pub const RESULT_MODULE: &str = "std.result";
pub const TEXT_MODULE: &str = "std.text";
pub const NUM_MODULE: &str = "std.num";

/// Primitive membership predicate for one sealed numeric family.
pub type NumericFamily = fn(Prim) -> bool;
/// `std.simd`, whose `Simd` and `Mask` are compiler-known types
/// (`types.simd.known`). No language rule needs it, so it is no
/// prerequisite of every program ([`item_modules`] leaves it out): a
/// program that does not use it never builds it, and its known ids then
/// match nothing.
pub const SIMD_MODULE: &str = "std.simd";
/// `std.durable`, whose `step` makes a function a step function
/// (`annot.step.recognized`). As with `std.simd`, no language rule needs
/// it in every program: only a program that imports it builds it.
pub const DURABLE_MODULE: &str = "std.durable";

/// A built-in constructor whose inherent implementations have one home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinHome {
    Primitive(hd_types::Prim),
    Option,
    Result,
}

/// The fixed homes of the built-in constructors. Ordinary nominal types
/// keep their declaring module as their home. Numeric-family targets all
/// expand to primitives with the same home, `NUM_MODULE`.
pub const BUILTIN_HOMES: &[(BuiltinHome, &str)] = &[
    (BuiltinHome::Primitive(hd_types::Prim::I8), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::I16), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::I32), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::I64), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::U8), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::U16), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::U32), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::U64), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::Usize), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::F32), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::F64), NUM_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::Bool), CORE_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::Char), TEXT_MODULE),
    (BuiltinHome::Primitive(hd_types::Prim::String), TEXT_MODULE),
    (BuiltinHome::Option, OPTION_MODULE),
    (BuiltinHome::Result, RESULT_MODULE),
];

/// Declaring modules of every compiler-known item, including ancestors.
/// This process-wide constant is derived from the known-item constructor,
/// never from an accumulating run's path table. Cost: O(K * D) once, for
/// the fixed K known paths of fixed depth D; no scan of program state.
#[must_use]
pub fn item_modules() -> &'static [String] {
    static MODULES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let paths = PathTable::new();
        let _ = KnownItems::new(&paths);
        (0..paths.len())
            .map(PathId::from_raw)
            .filter(|&id| paths.kind(id) == PathKind::Module)
            .map(|id| paths.display(id).to_string().replace('/', "."))
            .filter(|m| m != SIMD_MODULE && m != DURABLE_MODULE)
            .collect()
    });
    &MODULES
}

/// The std items and modules the compiler gives meaning to.
#[derive(Clone, Debug)]
pub struct KnownItems {
    // std.core
    pub any: DefId,
    pub any_val: DefId,
    pub any_ref: DefId,
    /// The prelude enum `Option[T]`, which `T?` names (`types.option.sugar`).
    pub option: DefId,
    pub result: DefId,
    pub list: DefId,
    pub map: DefId,
    // std.ops
    pub ops_module: PathId,
    /// The `std.core` module, which declares the built-in type identities.
    pub core_module: PathId,
    /// The `Fn[I, O, $R]` trait. In a type position the same declaration
    /// remains the compiler's `Fn[I, O, $R]` function type constructor.
    pub fn_trait: DefId,
    /// The `FnMut[I, O, $R]` trait, `Fn`'s supertrait.
    pub fn_mut_trait: DefId,
    pub tuple: DefId,
    // std.meta
    pub structure: DefId,
    pub union_type: DefId,
    /// The `'static` bound (`ref.generic.static`), a sealed trait no
    /// path names.
    pub static_bound: DefId,
    /// The owner of every type alias's own parameters
    /// (`types.alias.same`): an alias body names its parameter `k` as
    /// `ParamRef { owner: alias_params, index: k }`, by position, as
    /// rustc's `ParamTy` does. So `type B[S] = (A[S], A[S])` holds `A`'s
    /// body itself, an identity instance, and a chain of aliases interns
    /// one node per alias, not a copy of each body below it (#1984). No
    /// path names it.
    pub alias_params: DefId,
    /// `Facts`, whose `items` list may be inspected only after the value is
    /// proved to be declaration facts.
    pub facts: DefId,
    /// `Facts.find` and `Facts.find_ref`, whose lookups the fact proof
    /// folds to one slot ([`Self::is_fact_lookup`]).
    pub fact_find: DefId,
    pub fact_find_ref: DefId,
    /// `FieldRecord`, which a `Field` handle refers to.
    pub field: DefId,
    /// `VariantRecord`, which a `Variant` handle refers to.
    pub variant_record: DefId,
    pub walker: DefId,
    /// The data-only `Walker` hooks, whose defaults bridge to the ordinary
    /// variant/member protocol.
    pub walker_data_variant: DefId,
    pub walker_data_member: DefId,
    pub describer: DefId,
    pub source: DefId,
    /// `fills_defaults`, whose fact on a source implementation fills
    /// declared member defaults (`annot.impl-fact.fills-defaults.decl`).
    pub fills_defaults: DefId,
    /// `skips`, whose fact on a walker, describer or source
    /// implementation omits the members that carry a fact type
    /// (`annot.impl-fact.skips.decl`).
    pub skips: DefId,
    // std.meta
    pub inspectable: DefId,
    // std.num
    pub num: DefId,
    pub integer: DefId,
    numeric: [(DefId, NumericFamily); 5],
    pub float: DefId,
    // std.ops
    pub default: DefId,
    pub range: DefId,
    pub range_from: DefId,
    pub range_to: DefId,
    pub range_full: DefId,
    /// The std cursors a `for` over a `Range` or `RangeFrom` of integers
    /// iterates with (`flow.for.range.cursor`).
    pub range_iter: DefId,
    pub range_from_iter: DefId,
    pub template: DefId,
    pub num_suffix: DefId,
    pub str_prefix: DefId,
    pub index: DefId,
    /// `Index.index`, which a folded fact lookup reads its slot by.
    pub index_method: DefId,
    pub index_mut: DefId,
    pub index_set: DefId,
    pub apply: DefId,
    pub update: DefId,
    pub neg: DefId,
    pub not: DefId,
    pub add: DefId,
    pub sub: DefId,
    pub mul: DefId,
    pub div: DefId,
    pub rem: DefId,
    pub bit_and: DefId,
    pub bit_or: DefId,
    pub bit_xor: DefId,
    pub shl: DefId,
    pub shr: DefId,
    // std.cmp, std.hash, std.format
    pub eq: DefId,
    pub partial_ord: DefId,
    pub ord: DefId,
    pub ordering: DefId,
    pub hash: DefId,
    /// The keyed hashes a map buckets its keys by
    /// (spec/std/hash.md#r-std-hash.map.foldhash-fast): `std.rt.hash`'s seeded
    /// `hash_key` for a key that is not inline, `hash_string` for a string
    /// and `hash_integer` for any other inline key.
    pub map_key_hash: DefId,
    /// `std.hash.key_equal`, the by-value `Eq` comparison of two map keys
    /// that are not inline.
    pub key_equal: DefId,
    pub map_string_hash: DefId,
    pub map_integer_hash: DefId,
    pub display: DefId,
    pub debug: DefId,
    /// `std.meta`'s private decoders of a call-site record
    /// (spec/lang/07-functions.md "Call-Site Locations"): the checker lowers
    /// `Location::caller()` and `Location::caller_args()` to calls of them.
    pub site_location: DefId,
    pub site_args: DefId,
    /// `std.meta.site_function_text`: `dbg`'s `<fn name(..)>` from a
    /// call-site record (`module.dbg.value.function`).
    pub site_function_text: DefId,
    /// `std.format.dbg`, each reference to which the checker notes for the
    /// release check (spec/lang/10-modules.md "Release Builds And Dependencies").
    pub dbg: DefId,
    /// `std.ops.default`, the decorator that marks an enum's default
    /// variant for a derived `Default`.
    pub default_marker: DefId,
    /// `std.format.debug`, the prelude function whose bare call of a
    /// statement value the checker leaves unwarned.
    pub debug_fn: DefId,
    /// `std.format.DbgStructural`, the structural `dbg` rendering trait,
    /// and `std.remote.WireStructural`, the structural `Wire` codec's.
    pub dbg_structural: DefId,
    pub wire_structural: DefId,
    /// `std.format`'s REPL support functions, which render and record a
    /// REPL line's value.
    pub repl_text: DefId,
    pub repl_value: DefId,
    /// `std.text.StringBuilder`, which a template literal builds into.
    pub string_builder: DefId,
    // std.encoding
    pub serialize: DefId,
    pub deserialize: DefId,
    /// The serde facts the checker reads from declarations: `SkipNone`,
    /// the `EnumTagging` type with its `tag` and `untagged` constructors,
    /// and the `Rename`, `RenameAll` and `RenameCase` types with the
    /// `rename` and `rename_all` constructors.
    pub skip_none: DefId,
    /// Facts that remove the field's own key from a derived record.
    pub serde_skip: DefId,
    pub serde_flatten: DefId,
    pub serde_rest: DefId,
    pub enum_tagging: DefId,
    pub tag: DefId,
    pub untagged: DefId,
    pub rename_type: DefId,
    pub rename: DefId,
    pub rename_all_type: DefId,
    pub rename_all: DefId,
    pub rename_case: DefId,
    /// `std.process.Termination`, the trait a `main` result implements.
    pub termination: DefId,
    /// `std.rt.entry.host_provider`, which shares a host provider object.
    pub host_provider: DefId,
    // std.iter, std.convert, std.error
    pub iterator: DefId,
    pub iterable: DefId,
    /// `std.iter.FromListLiteral` and `FromMapLiteral`: what a list and a
    /// map literal build through (`expr.list.builder`, `expr.map.builder`).
    pub from_list_literal: DefId,
    pub from_map_literal: DefId,
    /// The trait items a sequence or a map crosses a host boundary
    /// through (`module.boundary.sequence`, `module.boundary.map-traits`):
    /// `std.rt.AsSpan` and `run_of_room`, and the literal builders' and
    /// the cursors' methods.
    pub boundary: BoundaryItems,
    pub from: DefId,
    pub error: DefId,
    // std.ops: cleanup protocols and the auto-registration marker
    pub disposable: DefId,
    pub async_disposable: DefId,
    pub auto_closing: DefId,
    /// The `Copy` marker (`ref.copy.marker`), a sealed trait the compiler
    /// answers from a type's structure.
    pub copy: DefId,
    /// `Clone` (`ref.clone.trait`), which every `Copy` type with no
    /// implementation of its own meets through `copy_clone`
    /// (`ref.clone.copy`).
    pub clone: DefId,
    /// `std.core.copy_clone`, the `clone` that fallback selects.
    pub copy_clone: DefId,
    /// `Marker`, `Send`, `Sync`, `Wire` (`module.marker.std`,
    /// `module.marker.sync`) and `Remote` (`module.remote.std`).
    pub marker: DefId,
    pub send: DefId,
    pub sync: DefId,
    pub wire: DefId,
    pub remote: DefId,
    /// `std.remote.CrossError` (`module.cross.decl`).
    pub cross_error: DefId,
    /// The built-ins `std.remote.remote` and `std.remote.handle_call`
    /// (`module.remote.builtin.remote`, `module.remote.handle-call`).
    pub remote_fn: DefId,
    /// `std.remote.Stub`, the type whose generated methods are every
    /// remote trait's stub (`module.remote.stub`).
    pub stub: DefId,
    pub handle_call: DefId,
    // std.task
    pub suspend: DefId,
    /// `std.rt.memory.Buffer`, raw memory whose room holds values of its
    /// type argument (`module.rt.buffer.type`).
    pub buffer: DefId,
    /// `std.simd.Simd` and `std.simd.Mask`, the vector types whose memory
    /// form the compiler lays out (`types.simd.known`).
    pub simd: DefId,
    pub mask: DefId,
    /// `std.rt.memory.Ptr`, an address that may point into what a
    /// reference reaches (`module.rt.ptr.as-ref`).
    pub ptr: DefId,
    /// `std.rt.Drop`, whose implementation a value's release glue calls
    /// before releasing its fields (`module.rt.drop.glue`).
    pub drop_trait: DefId,
    /// `std.rt.Drop.drop`.
    pub drop_method: DefId,
    /// `std.rt.memory.room` and `std.rt.alloc.alloc`, which a checked
    /// build's room allocation swaps for `std.rt.checked.allocate`.
    pub room: DefId,
    pub alloc: DefId,
    /// `std.rt.alloc.retain_value` and `release_value`: a count shim is
    /// one of these at its type (`hd_layout::shims`).
    pub retain_value: DefId,
    pub release_value: DefId,
    pub checked_allocate: DefId,
    /// `std.rt.memory.free_room` and `std.rt.cycle.collect`, whose
    /// `std.rt.alloc.free_block` a checked build swaps for
    /// `std.rt.checked.free_acyclic`.
    pub free_room: DefId,
    pub cycle_collect: DefId,
    pub free_block: DefId,
    /// `std.rt.alloc.free_sized`, the free in `free_room`, which a checked
    /// build swaps for `std.rt.checked.free_sized`, as it swaps
    /// `free_block` in `collect` for `checked_free_acyclic`.
    pub free_sized: DefId,
    pub checked_free_sized: DefId,
    /// `std.rt.cycle.hold_room`, which keeps a room's block for the
    /// collector to free: with `free_block`, a write through its block.
    pub hold_room: DefId,
    pub checked_free_acyclic: DefId,
    /// The `std.host` functions a host boundary calls
    /// (`hd_mono::HostItems`).
    pub host_encode: DefId,
    pub host_decode: DefId,
    pub package_encode: DefId,
    pub package_decode: DefId,
    pub block_on: DefId,
    /// `std.task.race`, whose call needs a task (`req.combinator.race-empty`).
    pub race: DefId,
    /// `std.task.all_list`, the engine of `join!`'s list form
    /// (`req.combinator.join-list`).
    pub all_list: DefId,
    // std.meta, std.testing
    pub annotate: DefId,
    /// `inline` and `cold`, the decorators that choose how calls of a
    /// function are compiled (`annot.inline.recognized`).
    pub inline: DefId,
    pub cold: DefId,
    /// `std.rt.hint.allocator`, the std-internal decorator of the
    /// runtime's allocator entries (`CallAttrs::alloc`, #3119).
    pub allocator: DefId,
    /// `std.durable.step`, the decorator that makes a function a step
    /// function, and `std.durable.step_do`, the call its body becomes
    /// (`annot.step.recognized`, `annot.step.body`).
    pub step: DefId,
    pub step_do: DefId,
    /// The test registration functions besides `it`
    /// (`module.testing.reg.calls-clone-input`), and the private std bodies that their
    /// test cases run, which take the generics of the registration
    /// function in order.
    /// `hd_run!`, legal only in an integration test module
    /// (`std-testing.hd-run.integration-only`).
    pub hd_run: DefId,
    /// `case_timeout`, which a test case's timeout argument lowers to.
    pub case_timeout: DefId,
    pub it_each: DefId,
    pub it_prop: DefId,
    pub it_prop_with: DefId,
    pub each_case: DefId,
    pub prop_case: DefId,
    pub prop_with_case: DefId,
    /// The runner capabilities that a test case's std body uses
    /// (`std-testing.runner.binding`).
    pub test_runner: DefId,
    pub test_execution: DefId,
    /// The sealed traits, in the order of the table in spec/lang/09-traits.md
    /// "Sealed Traits" (`trait.sealed.list`).
    sealed: [DefId; 21],
}

impl KnownItems {
    /// The std home of a built-in target's inherent implementations.
    /// Alias expansion has already supplied its semantic constructor.
    #[must_use]
    pub fn inherent_home(
        &self,
        pool: &hd_types::InternPool,
        ty: hd_types::Ty,
    ) -> Option<&'static str> {
        let target = match pool.get(ty) {
            hd_types::TyData::Prim(p) => BuiltinHome::Primitive(p),
            hd_types::TyData::Adt(hd_types::AdtId::Declared(def), _) if def == self.option => {
                BuiltinHome::Option
            }
            hd_types::TyData::Adt(hd_types::AdtId::Declared(def), _) if def == self.result => {
                BuiltinHome::Result
            }
            _ => return None,
        };
        BUILTIN_HOMES
            .iter()
            .find_map(|&(key, module)| (key == target).then_some(module))
    }

    /// A `Wire` crossing parameter of type `fn(..) -> T` as its callee holds
    /// it (`fn.crossing.lift`): `fn(bool, ..) -> Result[C, List[u8]]`, where
    /// `C` is the call's value, `T` or its cold `Suspend[T]`. For `false` it
    /// runs the literal here; for `true` it gives the literal's frame.
    #[must_use]
    pub fn crossing_code(&self, pool: hd_types::Types<'_>, f: hd_types::Ty) -> hd_types::Ty {
        use hd_types::{AdtId, Ty, TyData};
        let TyData::Fn {
            result, suspends, ..
        } = pool.get(f)
        else {
            return f;
        };
        let value = if suspends {
            pool.applied(self.suspend, result)
        } else {
            result
        };
        let bytes = pool.applied(self.list, Ty::prim(hd_types::Prim::U8));
        let result = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(self.result),
            pool.list(&[value, bytes]),
        ));
        pool.fn_led(f, Ty::BOOL, Some((result, false))).unwrap_or(f)
    }

    /// A struct declaration.
    #[must_use]
    pub fn is_struct(&self, item: &crate::Item) -> bool {
        matches!(item.data, crate::ItemData::Struct(_, _))
    }

    /// The sealed traits the solver's compiler-supplied rows answer
    /// (`crates/hd_check/DESIGN.md` (trait solver) §3.9).
    #[must_use]
    pub fn sealed(&self) -> hd_types::solver::SealedTraits {
        hd_types::solver::SealedTraits {
            any: self.any,
            any_val: self.any_val,
            any_ref: self.any_ref,
            inspectable: self.inspectable,
            tuple: self.tuple,
            fn_trait: self.fn_trait,
            fn_mut_trait: self.fn_mut_trait,
            structure: self.structure,
            union_type: self.union_type,
            static_bound: self.static_bound,
            copy: self.copy,
            clone: self.clone,
            list: self.list,
            map: self.map,
            suspend: self.suspend,
            marker: self.marker,
            send: self.send,
            sync: self.sync,
            wire: self.wire,
            remote: self.remote,
            ptr: self.ptr,
        }
    }

    /// Every known item, by its path. The ids exist whether or not the run
    /// declares the item; comparing against an absent one never matches.
    #[must_use]
    pub fn new(paths: &PathTable) -> Self {
        let module = |m: &str| {
            let mut segs = m.split('.');
            let mut p = paths.intern(PathId::NONE, PathKind::Package, segs.next().unwrap_or(""));
            for s in segs {
                p = paths.intern(p, PathKind::Module, s);
            }
            p
        };
        let item =
            |m: &str, n: &str| DefId::from_raw(paths.intern(module(m), PathKind::Item, n).raw());
        let inherent_method = |m: &str, imp: &str, n: &str| {
            let owner = paths.intern(module(m), PathKind::Impl, imp);
            DefId::from_raw(paths.intern(owner, PathKind::Member, n).raw())
        };
        let trait_method = |owner: DefId, n: &str| {
            DefId::from_raw(
                paths
                    .intern(PathId::from_raw(owner.raw()), PathKind::Member, n)
                    .raw(),
            )
        };
        let any = item(CORE_MODULE, "Any");
        let any_val = item(CORE_MODULE, "AnyVal");
        let any_ref = item(CORE_MODULE, "AnyRef");
        let structure = item(META_MODULE, "Structure");
        let union_type = item(META_MODULE, "UnionType");
        let static_bound = item(CORE_MODULE, "'static");
        let walker = item(META_MODULE, "Walker");
        let tuple = item(OPS_MODULE, "Tuple");
        let fn_trait = item(OPS_MODULE, "Fn");
        let fn_mut_trait = item(OPS_MODULE, "FnMut");
        let suspend = item(TASK_MODULE, "Suspend");
        let inspectable = item(META_MODULE, "Inspectable");
        let num = item(NUM_MODULE, "Num");
        let integer = item(NUM_MODULE, "Integer");
        let signed = item(NUM_MODULE, "Signed");
        let unsigned = item(NUM_MODULE, "Unsigned");
        let float = item(NUM_MODULE, "Float");
        let copy = item(CORE_MODULE, "Copy");
        let marker = item(META_MODULE, "Marker");
        let send = item(META_MODULE, "Send");
        let sync = item(META_MODULE, "Sync");
        let wire = item(META_MODULE, "Wire");
        let remote = item(REMOTE_MODULE, "Remote");
        let drop_trait = item(RUNTIME_MODULE, "Drop");
        Self {
            any,
            any_val,
            any_ref,
            option: item(CORE_MODULE, "Option"),
            result: item(CORE_MODULE, "Result"),
            list: item(LIST_MODULE, "List"),
            map: item(MAP_MODULE, "Map"),
            buffer: item("std.rt.memory", "Buffer"),
            simd: item(SIMD_MODULE, "Simd"),
            mask: item(SIMD_MODULE, "Mask"),
            ptr: item("std.rt.memory", "Ptr"),
            drop_trait,
            drop_method: trait_method(drop_trait, "drop"),
            room: item("std.rt.memory", "room"),
            alloc: item("std.rt.alloc", "alloc"),
            retain_value: item("std.rt.alloc", "retain_value"),
            release_value: item("std.rt.alloc", "release_value"),
            checked_allocate: item(CHECKED_MODULE, "allocate"),
            free_room: item("std.rt.memory", "free_room"),
            cycle_collect: item("std.rt.cycle", "collect"),
            free_block: item("std.rt.alloc", "free_block"),
            free_sized: item("std.rt.alloc", "free_sized"),
            checked_free_sized: item(CHECKED_MODULE, "free_sized"),
            hold_room: item("std.rt.cycle", "hold_room"),
            checked_free_acyclic: item(CHECKED_MODULE, "free_acyclic"),
            host_encode: item("std.host", "host_encode"),
            host_decode: item("std.host", "host_decode"),
            package_encode: item("std.host", "package_encode"),
            package_decode: item("std.host", "package_decode"),
            ops_module: module(OPS_MODULE),
            core_module: module(CORE_MODULE),
            fn_trait,
            fn_mut_trait,
            tuple,
            structure,
            union_type,
            static_bound,
            alias_params: item(CORE_MODULE, "'alias"),
            facts: item(META_MODULE, "Facts"),
            fact_find: inherent_method(META_MODULE, "impl Facts", "find"),
            fact_find_ref: inherent_method(META_MODULE, "impl Facts", "find_ref"),
            field: item(META_MODULE, "FieldRecord"),
            variant_record: item(META_MODULE, "VariantRecord"),
            walker,
            walker_data_variant: trait_method(walker, "data_variant"),
            walker_data_member: trait_method(walker, "data_member"),
            describer: item(META_MODULE, "Describer"),
            source: item(META_MODULE, "Source"),
            fills_defaults: item(META_MODULE, "fills_defaults"),
            skips: item(META_MODULE, "skips"),
            inspectable,
            num,
            integer,
            float,
            default: item("std.ops", "Default"),
            range: item("std.ops", "Range"),
            range_from: item("std.ops", "RangeFrom"),
            range_to: item("std.ops", "RangeTo"),
            range_full: item("std.ops", "RangeFull"),
            range_iter: item("std.ops", "RangeIter"),
            range_from_iter: item("std.ops", "RangeFromIter"),
            template: item("std.ops", "Template"),
            num_suffix: item("std.ops", "num_suffix"),
            str_prefix: item("std.ops", "str_prefix"),
            index: item("std.ops", "Index"),
            index_method: trait_method(item("std.ops", "Index"), "index"),
            index_mut: item("std.ops", "IndexMut"),
            index_set: item("std.ops", "IndexSet"),
            apply: item("std.ops", "Apply"),
            update: item("std.ops", "Update"),
            neg: item("std.ops", "Neg"),
            not: item("std.ops", "Not"),
            add: item("std.ops", "Add"),
            sub: item("std.ops", "Sub"),
            mul: item("std.ops", "Mul"),
            div: item("std.ops", "Div"),
            rem: item("std.ops", "Rem"),
            bit_and: item("std.ops", "BitAnd"),
            bit_or: item("std.ops", "BitOr"),
            bit_xor: item("std.ops", "BitXor"),
            shl: item("std.ops", "Shl"),
            shr: item("std.ops", "Shr"),
            disposable: item("std.ops", "Disposable"),
            async_disposable: item("std.ops", "AsyncDisposable"),
            auto_closing: item("std.ops", "AutoClosing"),
            copy,
            clone: item(CORE_MODULE, "Clone"),
            copy_clone: item(CORE_MODULE, "copy_clone"),
            eq: item(CORE_MODULE, "Eq"),
            partial_ord: item("std.cmp", "PartialOrd"),
            ord: item("std.cmp", "Ord"),
            ordering: item("std.cmp", "Ordering"),
            hash: item(CORE_MODULE, "Hash"),
            map_key_hash: item(HASH_RUNTIME_MODULE, "hash_key"),
            key_equal: item("std.hash", "key_equal"),
            map_string_hash: item(HASH_RUNTIME_MODULE, "hash_string"),
            map_integer_hash: item(HASH_RUNTIME_MODULE, "hash_integer"),
            display: item(FORMAT_MODULE, "Display"),
            debug: item(FORMAT_MODULE, "Debug"),
            site_location: item(META_MODULE, "site_location"),
            site_args: item(META_MODULE, "site_args"),
            site_function_text: item(META_MODULE, "site_function_text"),
            dbg: item(FORMAT_MODULE, "dbg"),
            default_marker: item("std.ops", "default"),
            debug_fn: item(FORMAT_MODULE, "debug"),
            dbg_structural: item(FORMAT_MODULE, "DbgStructural"),
            wire_structural: item(REMOTE_MODULE, "WireStructural"),
            repl_text: item(FORMAT_MODULE, "repl_text"),
            repl_value: item(FORMAT_MODULE, "repl_value"),
            string_builder: item("std.text", "StringBuilder"),
            serialize: item("std.encoding.serde", "Serialize"),
            deserialize: item("std.encoding.serde", "Deserialize"),
            skip_none: item("std.encoding.serde", "SkipNone"),
            serde_skip: item("std.encoding.serde", "Skip"),
            serde_flatten: item("std.encoding.serde", "Flatten"),
            serde_rest: item("std.encoding.serde", "Rest"),
            enum_tagging: item("std.encoding.serde", "EnumTagging"),
            tag: item("std.encoding.serde", "tag"),
            untagged: item("std.encoding.serde", "untagged"),
            rename_type: item("std.encoding.serde", "Rename"),
            rename: item("std.encoding.serde", "rename"),
            rename_all_type: item("std.encoding.serde", "RenameAll"),
            rename_all: item("std.encoding.serde", "rename_all"),
            rename_case: item("std.encoding.serde", "RenameCase"),
            termination: item("std.process", "Termination"),
            host_provider: item(ENTRY_MODULE, "host_provider"),
            iterator: item("std.iter", "Iterator"),
            iterable: item("std.iter", "Iterable"),
            from_list_literal: item("std.iter", "FromListLiteral"),
            from_map_literal: item("std.iter", "FromMapLiteral"),
            boundary: {
                let as_span = item("std.rt.memory", "AsSpan");
                let list = item("std.iter", "FromListLiteral");
                let map = item("std.iter", "FromMapLiteral");
                let iterable = item("std.iter", "Iterable");
                let iterator = item("std.iter", "Iterator");
                let exact = item("std.iter", "ExactSizeIterator");
                BoundaryItems {
                    as_span,
                    from_list: list,
                    from_map: map,
                    span_base: trait_method(as_span, "span_base"),
                    span_len: trait_method(as_span, "span_len"),
                    room: item("std.rt.memory", "room"),
                    run_of_room: item("std.rt.memory", "run_of_room"),
                    list_with_capacity: trait_method(list, "literal_with_capacity"),
                    push: trait_method(list, "literal_push"),
                    extend_run: trait_method(list, "literal_extend_run"),
                    map_with_capacity: trait_method(map, "literal_with_capacity"),
                    insert: trait_method(map, "literal_insert"),
                    iterable,
                    into_iter: trait_method(iterable, "into_iter"),
                    iterator,
                    next: trait_method(iterator, "next"),
                    exact,
                    len: trait_method(exact, "len"),
                }
            },
            from: item("std.convert", "From"),
            error: item("std.error", "Error"),
            suspend,
            block_on: item(TASK_MODULE, "block_on"),
            race: item(TASK_MODULE, "race"),
            all_list: item(TASK_MODULE, "all_list"),
            annotate: item(META_MODULE, "annotate"),
            inline: item("std.rt.hint", "inline"),
            cold: item("std.rt.hint", "cold"),
            allocator: item("std.rt.hint", "allocator"),
            step: item(DURABLE_MODULE, "step"),
            step_do: item(DURABLE_MODULE, "step_do"),
            hd_run: item(TESTING_MODULE, "hd_run"),
            case_timeout: item(TESTING_MODULE, "case_timeout"),
            it_each: item(TESTING_MODULE, "it_each"),
            it_prop: item(TESTING_MODULE, "it_prop"),
            it_prop_with: item(TESTING_MODULE, "it_prop_with"),
            each_case: item(TESTING_MODULE, "each_case"),
            prop_case: item(TESTING_MODULE, "prop_case"),
            prop_with_case: item(TESTING_MODULE, "prop_with_case"),
            test_runner: item(TESTING_MODULE, "TestRunner"),
            test_execution: item(TESTING_MODULE, "TestExecution"),
            numeric: [
                (num, |p| p.is_integer() || p.is_float()),
                (integer, Prim::is_integer),
                (float, Prim::is_float),
                (signed, |p| p.is_integer() && !p.is_unsigned()),
                (unsigned, Prim::is_unsigned),
            ],
            sealed: [
                any,
                any_val,
                any_ref,
                suspend,
                inspectable,
                structure,
                union_type,
                num,
                integer,
                signed,
                float,
                tuple,
                fn_trait,
                fn_mut_trait,
                static_bound,
                copy,
                marker,
                send,
                sync,
                wire,
                remote,
            ],
            marker,
            send,
            sync,
            wire,
            remote,
            cross_error: item(REMOTE_MODULE, "CrossError"),
            remote_fn: item(REMOTE_MODULE, "remote"),
            stub: item(REMOTE_MODULE, "Stub"),
            handle_call: item(REMOTE_MODULE, "handle_call"),
        }
    }

    /// `Fn` or `FnMut` when `d` is that function trait.
    #[must_use]
    pub fn fn_trait_name(&self, d: DefId) -> Option<&'static str> {
        // Both known trait IDs are interned and nonzero; NONE takes the
        // same fallback as every other declaration that is neither trait.
        if d == self.fn_trait {
            Some("Fn")
        } else if d == self.fn_mut_trait {
            Some("FnMut")
        } else {
            None
        }
    }

    /// The sealed traits (`trait.sealed.list`), which only the compiler
    /// and the standard library implement (`types.sealed.no-impl`).
    #[must_use]
    pub fn is_sealed(&self, d: DefId) -> bool {
        self.sealed.contains(&d)
    }
}

impl KnownItems {
    /// The variance the language gives a built-in collection's parameters
    /// (`types.variance.list`, `types.variance.map`). No marker states it
    /// and no surface check verifies it: `List.push` takes a `T` through
    /// `&mut self`, which `types.variance.surface.mut-self` would count.
    #[must_use]
    pub fn language_variance(&self, def: DefId) -> Option<&'static [i8]> {
        if def == self.list {
            Some(&[1])
        } else if def == self.map {
            Some(&[0, 1])
        } else {
            None
        }
    }

    /// Whether `def` is a `Facts` lookup by fact type, `find` or
    /// `find_ref`.
    #[must_use]
    pub fn is_fact_lookup(&self, def: DefId) -> bool {
        def != DefId::NONE && (def == self.fact_find || def == self.fact_find_ref)
    }

    /// The `simd-lane-count` message for the written `def[args]` when
    /// `def` is `Simd` or `Mask` and its known count `args[1]` is no lane
    /// count (`types.simd.lane-count.type`); `None` otherwise, after two
    /// comparisons for any other type. A count that is a const parameter
    /// is checked where generic code is instantiated.
    #[must_use]
    pub fn lane_count_error(
        &self,
        def: DefId,
        count: impl FnOnce() -> Option<hd_types::TyData>,
        shown: impl FnOnce() -> String,
    ) -> Option<String> {
        if def == DefId::NONE || def != self.simd && def != self.mask {
            return None;
        }
        match count()? {
            hd_types::TyData::Const(hd_types::ConstValue::Int { bits, .. })
                if !hd_base::limits::simd_lanes(bits) =>
            {
                Some(hd_base::limits::simd_lane_count_message(&shown(), bits))
            }
            _ => None,
        }
    }
}

/// The sealed traits of std modules that are no language prerequisite
/// (`trait.sealed.atomic-value`, `trait.sealed.lane`), by module and name. A known item's
/// module is checked for every program ([`item_modules`]), so these are
/// matched by path where an implementation is lowered instead: one
/// comparison per `impl` of a trait, and `std.sync` stays unbuilt in a
/// program that does not use it.
pub const SEALED_BY_PATH: &[(&str, &str)] = &[
    ("std.sync", "AtomicValue"),
    ("std.sync", "AtomicInt"),
    (SIMD_MODULE, "Lane"),
    (SIMD_MODULE, "IntLane"),
    (SIMD_MODULE, "FloatLane"),
    (SIMD_MODULE, "SignedLane"),
];

/// The implementers of a sealed trait a blanket implementation may range
/// over (`trait.target.sealed-blanket`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlanketSet {
    /// The types std lists by one impl each: the numeric, lane and atomic
    /// traits.
    Listed,
    /// The function types of one signature: `Fn` and `FnMut`.
    Function,
}

impl KnownItems {
    /// The set a blanket implementation bounded by `d` ranges over, when
    /// `d` is a sealed trait whose implementers are a list or one
    /// signature's function types (`trait.target.sealed-blanket`).
    #[must_use]
    pub fn blanket_set(&self, paths: &PathTable, d: DefId) -> Option<BlanketSet> {
        if d == DefId::NONE {
            None
        } else if d == self.fn_trait || d == self.fn_mut_trait {
            Some(BlanketSet::Function)
        } else if d == self.num
            || d == self.integer
            || d == self.float
            || (!self.is_sealed(d) && self.is_sealed_trait(paths, d))
        {
            Some(BlanketSet::Listed)
        } else {
            None
        }
    }

    /// The sealed families admitted for std numeric implementations
    /// (trait.target.numeric-family). Membership is independent of which
    /// modules have already been lowered.
    #[must_use]
    pub(crate) fn numeric_family(&self, d: DefId) -> Option<NumericFamily> {
        self.numeric
            .iter()
            .find(|(id, _)| *id == d)
            .map(|(_, test)| *test)
    }

    /// Whether `d` is sealed: a known sealed trait, or one of
    /// [`SEALED_BY_PATH`].
    #[must_use]
    pub fn is_sealed_trait(&self, paths: &PathTable, d: DefId) -> bool {
        self.is_sealed(d)
            || self.numeric_family(d).is_some()
            || SEALED_BY_PATH.iter().any(|&(m, n)| {
                let mut segs = m.split('.');
                let mut at = paths.find(PathId::NONE, PathKind::Package, segs.next().unwrap_or(""));
                for s in segs {
                    at = at.and_then(|p| paths.find(p, PathKind::Module, s));
                }
                at.and_then(|m| paths.find(m, PathKind::Item, n))
                    .is_some_and(|p| p.raw() == d.raw())
            })
    }
}

/// The prelude (spec/lang/10-modules.md#prelude) as fixed uses: origin
/// module and names. `lib/std/prelude.hd` re-exports exactly these; a test
/// checks the two agree. The `std.testing` row is test code only.
pub const PRELUDE: &[(&str, &[&str])] = &[
    (
        CORE_MODULE,
        &[
            "never", "bool", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "usize", "f32",
            "f64", "char", "string", "void", "Any", "AnyVal", "AnyRef", "Option", "Result",
            "panic", "box",
        ],
    ),
    ("std.collections", &["List", "Map"]),
    (FORMAT_MODULE, &["Display", "Debug", "debug", "dbg"]),
    ("std.cmp", &["Eq", "PartialOrd", "Ord", "Ordering"]),
    ("std.hash", &["Hash"]),
    (
        "std.iter",
        &[
            "Iterator",
            "Iterable",
            "DoubleEndedIterator",
            "ExactSizeIterator",
        ],
    ),
    ("std.console", &["Console", "ConsoleError", "println"]),
    (TASK_MODULE, &["Suspend"]),
    ("std.ops", &["Copy", "Clone"]),
];

/// The prelude names of test code (`module.prelude.test-assertions`): bound only
/// in test code, but no declaration of a module may take their place.
pub(crate) const TEST_PRELUDE: &[(&str, &[&str])] =
    &[(TESTING_MODULE, &["it", "assert", "assert_equal"])];

/// Whether `module` is a runtime module, `std.rt` or one under it
/// (`module.rt.std-only`).
#[must_use]
pub fn runtime_module(module: &str) -> bool {
    module
        .strip_prefix(RUNTIME_MODULE)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The prelude rows `module` sees: `std.core` and runtime modules see
/// only `std.core`'s names (`module.core.prelude`,
/// `module.rt.core-prelude`); every other module sees them all.
#[must_use]
pub fn prelude_rows(module: &str) -> &'static [(&'static str, &'static [&'static str])] {
    if module == CORE_MODULE || runtime_module(module) {
        &PRELUDE[..1]
    } else {
        PRELUDE
    }
}
