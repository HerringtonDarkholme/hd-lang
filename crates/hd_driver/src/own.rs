//! The ownership passes' place in the driver (`docs/compiler/tir-v2.md`,
//! "Where and when the passes run", "What the passes read"): every body
//! the program reaches goes through `hd_tir::own` once, after decoding
//! (`Run::body_of`) or after collection generates it (a supplied or a
//! `dbg` body); a std body in a dev build is owned once per toolchain
//! and settings and stored (`Run::owned_std_key`), and a package body
//! once per body, program declarations and bodies read
//! (`Run::package_owned_key`), and a generic instance once per instance
//! key, generic body, program declarations and bodies read
//! (`Run::instance_owned_key`). Checked and debug
//! builds, and any build that asks
//! (`Packages::verify_own`), verify the result
//! (`hd_tir::ir::verify_owned`). [`Env`] answers the passes' own
//! questions from signatures and layouts, and remembers each answer for
//! the run. Three steps read other bodies, so a body's owned form depends
//! on its callees' bodies too: the folds and the inliner that run before
//! the passes ([`Env::fold_and_inline`]) copy callees' checked bodies,
//! argument promotion ([`Env::promoted_copy`]) reads a callee's owned
//! body, and a default body's result type is its checked body's root.

use hd_base::SliceSort as _;
use hd_types::ANON_SUM;
use hd_types::AdtId;
use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write as _;

use hd_base::HashMap;
use hd_base::{DefId, Hash128, NotImplemented, StableHasher, Stage, StageResult};
use hd_mono::ProgramEnv;
use hd_mono::layout::LayoutEnv as _;
use hd_opt::cleanup::{Cleanup, CleanupEnv};
use hd_opt::inline::{InlineHint, OptEnv};
use hd_opt::passes::flags;
use hd_opt::steps::{Input::Flag, Input::Release, Step, fact};
use hd_opt::structure_specialize::GeneratedHandle;
use hd_resolve::AllocKind;
use hd_tir::inline::Chosen;
use hd_tir::ir::{Body, Callee, ChoiceKind, Tag};
use hd_tir::own::{CallMemory, OwnCx, OwnScratch, Pass, Summary, Tri, Uncopied};
use hd_tir::replay::pass;
use hd_types::solver::{
    BodyMemo, ConcreteTraitRef, ParamEnv, Selection, SolveCx, Solver, TableSolver, TraitRef,
};
use hd_types::{InternPool, Ty, TyData, TyList};

use super::{Env, LazyBody, ProgramTables, Run, lock};

/// One actually visited type projection: field `field` of type `ty`, of
/// variant `variant` for an enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PlacePart {
    ty: Ty,
    variant: Option<u32>,
    field: u32,
}

pub(super) type PlaceSubstitutions = HashMap<(DefId, TyList), HashMap<Ty, Ty>>;

impl Env<'_> {
    /// O(1) indexed declaration access; substitute just the selected field.
    /// Cache each type edge, never copy/scan every field for each reference.
    /// The type of field `field` of a `ty`, at `variant` of an enum.
    pub(super) fn field_part(&self, ty: Ty, variant: Option<u32>, field: u32) -> Option<Ty> {
        self.own_place_part(PlacePart { ty, variant, field })
    }

    fn own_place_part(&self, key: PlacePart) -> Option<Ty> {
        if let Some(hit) = lock(&self.run.own_place_parts).get(&key) {
            return *hit;
        }
        let pool = &self.run.pool;
        let field = key.field;
        let found = match pool.get(key.ty) {
            TyData::Adt(AdtId::Product { .. }, args) => {
                pool.list_items(args).get(field as usize).copied()
            }
            TyData::Adt(ANON_SUM, members) if field == 0 => key
                .variant
                .and_then(|v| pool.list_items(members).get(v as usize).copied()),
            TyData::Adt(AdtId::Declared(def), args) => {
                let raw = self.p.items.get(def).and_then(|item| match &item.data {
                    hd_resolve::ItemData::Struct(fields, _) => {
                        fields.get(field as usize).map(|f| f.ty)
                    }
                    hd_resolve::ItemData::Newtype(inner, _) if field == 0 => Some(*inner),
                    hd_resolve::ItemData::Enum {
                        shared, variants, ..
                    } => match key.variant {
                        Some(v) => variants
                            .get(v as usize)
                            .and_then(|v| v.fields.get(field as usize))
                            .map(|f| f.ty),
                        None => shared.get(field as usize).map(|f| f.ty),
                    },
                    _ => None,
                });
                raw.map(|t| {
                    let owner = self.generics_owner(def);
                    let parent = self.parent(owner);
                    let offset = parent.map_or(0, |(_, n)| n);
                    let arguments = pool.list_items(args);
                    // The substitution is a pure pool walk: no Env callback while
                    // holding this cache. All fields share its child memo.
                    let mut contexts = lock(&self.run.own_place_substs);
                    let memo = contexts.entry((def, args)).or_default();
                    place_types::substitute(
                        pool,
                        t,
                        memo,
                        &|p| {
                            if p.owner == owner {
                                arguments.get(offset + usize::from(p.index)).copied()
                            } else if parent.is_some_and(|(o, _)| p.owner == o) {
                                arguments.get(usize::from(p.index)).copied()
                            } else {
                                None
                            }
                        },
                        || {},
                    )
                })
            }
            _ => None,
        };
        lock(&self.run.own_place_parts).insert(key, found);
        found
    }
}

mod effects;
pub(crate) mod place_types;
mod program;
pub(crate) mod reuse;
mod walk;

thread_local! {
    /// What a checked count report names the program being built by: a
    /// test harness sets it before each build ([`copy_report_label`]).
    static COPY_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Names the builds this thread runs next in a checked count report: a
/// conformance case's path.
pub fn copy_report_label(label: &str) {
    COPY_LABEL.with(|l| label.clone_into(&mut l.borrow_mut()));
}

/// The harness's source label also resolves a virtual `main.hd` in a
/// checked count report; it never participates in ownership decisions.
#[cfg(feature = "checked-report")]
pub(super) fn count_report_label() -> String {
    COPY_LABEL.with(|l| l.borrow().clone())
}

/// The run's release summaries (`crates/hd_opt/DESIGN.md` §9,
/// "What a summary says"): per instance the passes ran over, what its code
/// says of its parameters. Only looked up, never iterated, so output
/// stays deterministic. Type checking never reads it.
#[derive(Default)]
pub(super) struct Summaries {
    by_item: std::sync::Mutex<HashMap<Node, Summary>>,
    /// The members of recursive strongly connected components, each with
    /// its component's first member in path order: a call between two
    /// members reads the component's fixed point
    /// ([`Env::component_borrows`]).
    cycle: std::sync::Mutex<HashMap<Node, Node>>,
    /// The entries the passes read of other components, each read
    /// recorded as it is answered ([`reuse::Recorded`]).
    recorded: reuse::Recorded,
    effect_indices:
        std::sync::Mutex<HashMap<(DefId, Ty), std::sync::Arc<hd_tir::own::EffectIndex>>>,
    effect_depths: std::sync::Mutex<HashMap<Ty, u32>>,
    /// The inliner's copies and the functions it found recursive.
    inline: hd_opt::inline::Memo,
    /// Per item, type arguments and whether of the exclusive copy, its
    /// promoted copy (#1151, [`Env::promoted_copy`]), once asked.
    promoted: std::sync::Mutex<HashMap<PromotedKey, Option<Exclusive>>>,
    /// Each instance's [`Env::stable_id`], once made.
    ids: std::sync::Mutex<HashMap<Node, Hash128>>,
    /// The instances `recorded` and `by_item` hold an entry of, by [`Env::stable_id`]: a stored component's
    /// recorded read names its callee so (`reuse`). One missing here has
    /// no entry in any of them.
    nodes: std::sync::Mutex<HashMap<Hash128, Node>>,
    /// Per instance, what a call of it may write as the inliner reads it,
    /// and a digest of what lies below ([`Env::resolved_effects`]): whole
    /// components only, never partial, unlike `memory`.
    resolved: std::sync::Mutex<HashMap<Node, effects::Resolved>>,
    alloc_guards: std::sync::Mutex<HashMap<Node, effects::Removal>>,
}

/// An instance the summaries describe: an item and its type arguments as
/// collection keys them (`hd_mono::rowless`). A non-generic item's, and
/// a generic item's own body's, has none.
pub(super) type Node = (DefId, TyList);

#[derive(Clone, Copy)]
pub(super) struct ColdSignature {
    item: DefId,
    params: TyList,
    dynamic_receiver: bool,
}

/// A promoted copy's item, type arguments, whether of the exclusive copy,
/// and the parameters its call may pass by value and lend with no count
/// ([`Env::promoted_copy`]).
type PromotedKey = (DefId, TyList, bool, u64, u64);

/// What [`Env::own_passes`] gives: the body after the passes, its
/// summary and parameter fields when asked, and the parameters it relies
/// on staying exclusive.
pub(super) struct Passed {
    pub(super) body: Body,
    pub(super) summary: Option<Summary>,
    pub(super) relies: u64,
    pub(super) fields: Option<hd_tir::own::ParamFields>,
}

/// An exclusive copy: the parameters it relies on, and the body after the
/// passes ([`Summaries::exclusive`]).
pub(super) type Exclusive = (u64, std::sync::Arc<Body>);

/// The `own` view's line for `body`'s summary in `all`: its kept
/// parameters, by local, those it borrows, the one every result is, and
/// whether it is
/// recursive; `summary none` for a function with none (one that suspends),
/// nothing for any other body.
pub(super) fn summary_line(body: &Body, all: &Summaries) -> String {
    use hd_tir::ir::BodyKind;
    let node = (body.item, TyList::EMPTY);
    let Some(s) = all.of(node) else {
        let function = matches!(body.kind, BodyKind::Fn | BodyKind::DeriveInstance);
        return if function { "summary none\n" } else { "" }.to_owned();
    };
    let params = hd_tir::own::params(body);
    let kept: Vec<String> = (params.iter().enumerate())
        .filter(|&(k, _)| s.kept & (1 << k) != 0)
        .map(|(_, l)| format!("${l}"))
        .collect();
    let mut line = format!("summary kept [{}]", kept.join(" "));
    let borrows: Vec<String> = (params.iter().enumerate())
        .filter(|&(k, _)| s.borrows & (1 << k) != 0)
        .map(|(_, l)| format!("${l}"))
        .collect();
    if !borrows.is_empty() {
        let _ = write!(line, " borrows [{}]", borrows.join(" "));
    }
    if let Some(&l) = s.returns.and_then(|k| params.get(usize::from(k))) {
        let _ = write!(line, " returns ${l}");
    }
    if s.writes {
        line.push_str(" writes");
    }
    if let Some(relies) = all.recorded.view_relies(node) {
        let on: Vec<String> = (params.iter().enumerate())
            .filter(|&(k, _)| relies & (1 << k) != 0)
            .map(|(_, l)| format!("${l}"))
            .collect();
        let _ = write!(line, " relies [{}]", on.join(" "));
    }
    if lock(&all.cycle).contains_key(&node) {
        line.push_str(" recursive");
    }
    line.push('\n');
    line
}

impl Summaries {
    /// The summary of instance `node`'s body, once the passes have run
    /// over it.
    pub(super) fn of(&self, node: Node) -> Option<Summary> {
        lock(&self.by_item).get(&node).copied()
    }

    /// Instance `node`'s exclusive copy and the parameters it relies on,
    /// if its passes would borrow differently in exclusive mode, read as
    /// `node`'s caller reads it ([`reuse::Recorded::exclusive`]).
    pub(super) fn exclusive(&self, run: &Run<'_>, node: Node) -> Option<Exclusive> {
        self.recorded.exclusive(run, node)
    }
}

/// As in rustc’s `SelectionCache`, key the answer by the entire question.
/// The impl environment is fixed during one body's synchronous passes.
/// Each body must record its own declaration reads, so even a negative
/// answer expires before the next body. Restore any outer scope on unwind.
/// Expected O(1) per probe, O(distinct interned trait calls) space.
type TargetMap = HashMap<Callee, Option<Node>>;

thread_local! {
    static TARGETS: RefCell<Option<TargetMap>> = const { RefCell::new(None) };
}

struct Targets(Option<TargetMap>);

impl Targets {
    fn enter() -> Self {
        Self(TARGETS.replace(Some(TargetMap::default())))
    }

    fn lookup(callee: &Callee, resolve: impl FnOnce() -> Option<Node>) -> Option<Node> {
        let Some(hit) = TARGETS.with_borrow(|slot| slot.as_ref().map(|m| m.get(callee).copied()))
        else {
            return resolve();
        };
        crate::work::target_probe(hit.is_none());
        if let Some(answer) = hit {
            return answer;
        }
        let answer = resolve();
        TARGETS.with_borrow_mut(|slot| {
            if let Some(map) = slot {
                map.insert(callee.clone(), answer);
            }
        });
        answer
    }
}

impl Drop for Targets {
    fn drop(&mut self) {
        TARGETS.set(self.0.take());
    }
}

thread_local! {
    /// The passes' tables, reused across every body a thread runs them on.
    static SCRATCH: RefCell<OwnScratch> = RefCell::new(OwnScratch::default());
    /// The rooting step's tables, for the bodies collection generates.
    static ROOTS: RefCell<hd_tir::ir::RootTables> = RefCell::new(hd_tir::ir::RootTables::default());
}

/// The intrinsics that read only their arguments and write nothing
/// (`OwnCx::may_write`): the scalar square root, a trait value's downcasts
/// and type identity, which compare its type and return it or nothing,
/// the reads and conversions of a string, a character or a number, which
/// return a scalar or a new value, an integer's bit counts and bounds, a
/// raw load, which reads memory and changes none, and the panic, which
/// never returns.
/// One that writes through a `&mut` argument is not here: a caller's
/// passes read that write from `may_write` alone.
const PURE_INTRINSICS: &[&str] = &[
    "sqrt",
    "threads_reachable",
    "int_wrapping_add",
    "int_wrapping_sub",
    "int_wrapping_mul",
    "int_widening_mul",
    "int_trailing_zeros",
    "int_leading_zeros",
    "int_count_ones",
    "int_rotate_left",
    "int_rotate_right",
    "int_min",
    "int_max",
    "ptr_offset",
    "mem_string_bytes",
    "mem_ref_address",
    "mem_load_u8",
    "mem_load_u16",
    "mem_load_u32",
    "mem_load_u64",
    "ptr_size_of",
    "ptr_align_of",
    "ptr_needs_drop",
    "ptr_ref",
    "ptr_mut",
    "downcast_ref",
    "downcast_mut",
    "type_id_of",
    "bytes_len",
    "bytes_at",
    "bytes_index",
    "bytes_index_set",
    "bytes_index_pair",
    "bytes_mismatch",
    "bytes_slice",
    "string_from_bytes",
    "string_lower",
    "string_upper",
    "char_from_scalar",
    "char_scalar",
    "panic",
    "panic_message",
];

/// The intrinsics that own their value arguments, as a function's value
/// parameters do: `string_from_bytes` takes over the raw buffer or string
/// room it is given (`std.rt.bytes`), so the call consumes it, moved in at
/// its last use;
/// `thread_spawn` keeps its closure's environment in the thread's block,
/// whose thread runs it (`module.rt.thread.spawn`).
const OWNING_INTRINSICS: &[&str] = &["string_from_bytes", "thread_spawn"];

impl Env<'_> {
    /// The compiler-known raw-memory relation of an intrinsic, or of a
    /// runtime allocator entry that std declares with `@allocator`, as
    /// rustc's `#[rustc_allocator]` and LLVM's `allockind` declare one
    /// (#3119). `.Fresh` returns a fresh block; `.Free` writes only
    /// through the block its first argument gives. Besides, each writes
    /// only the allocator's and collector's own state, which no value
    /// reaches. Any other hd function earns its summary from the write
    /// walk over its code, as `concat_all` does.
    fn declared_call_memory(&self, callee: &Callee) -> CallMemory {
        let Callee::Item { def, .. } = callee else {
            return CallMemory::None;
        };
        match self
            .p
            .items
            .get(*def)
            .map_or(AllocKind::None, hd_resolve::Item::alloc)
        {
            AllocKind::Fresh => return CallMemory::Allocate,
            AllocKind::Free => return CallMemory::Write(0),
            AllocKind::None => {}
        }
        match self.intrinsic(*def).as_deref() {
            Some("mem_new_string") => CallMemory::Allocate,
            Some("mem_string_bytes" | "ptr_offset") => CallMemory::Derive(0),
            Some("mem_load_u8" | "mem_load_u16" | "mem_load_u32" | "mem_load_u64") => {
                CallMemory::Load(0)
            }
            Some("mem_ref_address") => CallMemory::Address(0),
            Some(
                "mem_store_u8"
                | "mem_store_u16"
                | "mem_store_u32"
                | "mem_store_u64"
                | "mem_copy"
                | "mem_fill"
                | "mem_atomic_add_u32"
                | "mem_atomic_sub_u32"
                | "mem_atomic_cmpxchg_u32"
                | "mem_atomic_store_u32"
                | "mem_atomic_swap_u32"
                | "mem_atomic_and_u32"
                | "mem_atomic_or_u32"
                | "mem_atomic_xor_u32"
                | "mem_atomic_store_u64"
                | "mem_atomic_add_u64"
                | "mem_atomic_sub_u64"
                | "mem_atomic_cmpxchg_u64"
                | "mem_atomic_swap_u64"
                | "mem_atomic_and_u64"
                | "mem_atomic_or_u64"
                | "mem_atomic_xor_u64"
                | "thread_spawn",
            ) => CallMemory::Write(0),
            Some("format_int") => CallMemory::Write(1),
            _ => CallMemory::None,
        }
    }

    /// What a call of `callee` may write by its declaration alone: the
    /// answer of [`OwnCx::call_writes`] where no summary holds one.
    fn declared_writes(&self, callee: &Callee) -> hd_tir::own::memory_effects::Writes {
        use hd_tir::own::memory_effects::Writes;
        if self.declared_may_write(callee) {
            Writes::EXTERNAL
        } else {
            Writes::default()
        }
    }

    /// [`OwnCx::may_write`] without a release summary: declarations and
    /// the generator's cached proof of a whole factory family. No query
    /// recursively owns another body.
    fn declared_may_write(&self, callee: &Callee) -> bool {
        if let Callee::Item { def, targs } = *callee
            && matches!(
                hd_structure::generated_body(&self.run.names(), def),
                Some(hd_structure::GeneratedBody::Handle(_))
            )
            && let Some(&target) = self.run.pool.list_items(targs).first()
            && !self.is_open(target)
            && let Ok(Some(family)) = self.raw_supplied_family(def, target)
            && family.index.contains_key(&def)
            && family.factories_read_only
        {
            return false;
        }
        self.intrinsic_may_write(callee)
    }

    /// The base declaration policy, also used while proving generated
    /// families. It does not enter another generated-family query.
    fn intrinsic_may_write(&self, callee: &Callee) -> bool {
        if let Callee::Item { def, .. } = *callee {
            // Retain the existing reuse edge even on the builtin fast path.
            note_reads(&[def]);
        }
        if self.call_reads(callee).is_some() {
            return false;
        }
        let readonly = |def| {
            self.intrinsic(def)
                .is_some_and(|key| PURE_INTRINSICS.contains(&key.as_str()))
        };
        match *callee {
            Callee::Item { def, .. } => !readonly(def),
            Callee::TraitMethod {
                method,
                self_ty,
                choice: (ChoiceKind::Impl, owner),
                ..
            } if matches!(self.run.pool.get(self_ty), TyData::Prim(_)) => {
                let implementation = self.impl_method(DefId::from_raw(owner), method);
                !implementation.is_some_and(readonly)
            }
            Callee::TraitMethod {
                method,
                self_ty,
                choice: (ChoiceKind::Builtin, _),
                ..
            } if matches!(self.run.pool.get(self_ty), TyData::Prim(_)) => !readonly(method),
            Callee::TraitMethod { .. } => true,
        }
    }
}

/// One run's shared Copy answers and associated-type normal forms.
#[derive(Default)]
pub(super) struct CopyFacts {
    memo: HashMap<Ty, hd_check::CopyAnswer>,
    normal: hd_types::solver::ConcreteNorm,
}

/// The most bytes a room holds on `target`, which bounds a list's length
/// ([`hd_opt::prove::Cx::field_max`]): its block's pages, with the
/// 128 KiB the allocator keeps, fit the target's address space
/// (`module.rt.memory.pages.wasm32`, `module.rt.memory.pages.wasm64`).
/// On Wasm64 std refuses at most the Wasm32 limit's bytes or the heap's,
/// both within this bound, so a proof from it holds.
const fn room_bytes(target: hd_base::WasmTarget) -> u64 {
    match target {
        hd_base::WasmTarget::Wasm32 => hd_wasm::ROOM_BYTES,
        hd_base::WasmTarget::Wasm64 => 0xffff_ffff_fffe_0000,
    }
}

/// The check proofs' type and call facts (`hd_opt::prove`), from the
/// backend's layout and the call record.
impl hd_opt::prove::Cx for Env<'_> {
    fn names(&self) -> Option<hd_tir::replay::Names<'_>> {
        Some(self.tables())
    }
    fn target(&self) -> hd_base::WasmTarget {
        self.run.pool.target()
    }
    fn tracked(&self, t: Ty) -> bool {
        hd_layout::tracked(&self.run.pool, self, t)
    }
    fn release_effect(&self, t: Ty) -> bool {
        hd_layout::counted(&self.run.pool, self, t)
    }
    fn load_name(&self) -> hd_base::Symbol {
        self.run.syms.intern("$load")
    }
    fn tuple(&self, t: Ty) -> bool {
        let t = hd_mono::layout::strip_newtype(&self.run.pool, self, t);
        matches!(self.run.pool.get(t), TyData::Adt(AdtId::Product { .. }, _))
    }
    fn ref_target(&self, t: Ty) -> Option<(Ty, bool)> {
        match hd_layout::kind(&self.run.pool, self, t) {
            hd_layout::Kind::Ref { target, fat, .. } => Some((target, fat)),
            hd_layout::Kind::Value => None,
        }
    }
    fn field(&self, t: Ty, k: u32) -> Option<Ty> {
        hd_layout::field_ty(&self.run.pool, self, t, k)
    }
    fn intrinsic(&self, callee: &Callee) -> Option<String> {
        match callee {
            Callee::Item { def, .. } => ProgramEnv::intrinsic(self, *def),
            Callee::TraitMethod { .. } => None,
        }
    }
    fn shared_ref(&self, t: Ty) -> bool {
        matches!(
            self.run.pool.get(t),
            TyData::Ref {
                mutable: false,
                counted: false,
                ..
            }
        )
    }
    fn mutable_ref(&self, t: Ty) -> bool {
        matches!(
            self.run.pool.get(t),
            TyData::Ref {
                mutable: true,
                counted: false,
                ..
            }
        )
    }
    fn call_writes(&self, callee: &Callee) -> bool {
        OwnCx::call_writes(self, callee).any()
    }
    fn room_pointer(&self, b: &Body, word: u32) -> bool {
        OwnCx::room_pointer(self, b, word)
    }
    fn vector_lanes(&self, t: Ty) -> Option<u32> {
        Some(self.lane_shape(t)?.lanes)
    }
    fn checked_arithmetic(&self, b: &Body) -> bool {
        !self.run.gates.reads(Step::Prove, Release)
            && !hd_wasm::runtime_item(&self.run.names().path(b.item))
    }
    fn field_max(&self, t: Ty, k: u32) -> Option<u64> {
        let list = self.run.known.list;
        let elem = self.run.pool.sole_arg(self.strip(t), list)?;
        let hd_resolve::ItemData::Struct(fields, _) = &self.p.items.get(list)?.data else {
            return None;
        };
        if self.run.names().text(fields.get(k as usize)?.name) != "len" {
            return None;
        }
        let size = hd_layout::mem(&self.run.pool, self, elem).ok()?.size;
        (size > 0).then(|| room_bytes(self.run.pool.target()) / u64::from(size))
    }
}

impl Env<'_> {
    /// `hd_opt::clone_copy` of `body`, recorded.
    fn clone_copy(&self, body: &mut Body) -> bool {
        let clone = self.run.known.clone;
        hd_tir::replay::pass(
            || Some(self.tables()),
            "clone_copy",
            body,
            |body, rec| {
                rec.given("clone", clone);
                hd_opt::clone_copy::run(body, clone)
            },
        )
    }

    /// The run's tables, by which a recording of a pass names its ids
    /// (`hd_tir::replay`).
    pub(super) fn tables(&self) -> hd_tir::replay::Names<'_> {
        (&self.run.pool, &self.run.paths, &self.run.syms)
    }

    /// Whether argument `k` of a call of `callee` leaves the call with
    /// nothing keeping it (#1449): its parameter is a bare type parameter
    /// of the callee's own that no lifetime bounds and no other parameter
    /// and no result names. Such a value, a closure among them, may hold
    /// local references (`ref.generic.outlives.argument`), so the callee
    /// can keep it nowhere: a place that outlives the call asks `'static`
    /// (`ref.generic.static.capture`). A suspending callee's frame and an
    /// intrinsic's code keep their arguments. Cost: one walk of the
    /// callee's signature.
    fn leaves_with_nothing(&self, callee: &Callee, k: usize) -> bool {
        let Callee::Item { def, .. } = *callee else {
            return false;
        };
        if self.intrinsic(def).is_some() || ProgramEnv::suspends(self, def) {
            return false;
        }
        let Some(sig) = self.sig(def) else {
            return false;
        };
        let pool = self.run.pool.types();
        let Some(&(_, p)) = sig.params.get(k) else {
            return false;
        };
        let TyData::Param(param) = pool.get(p) else {
            return false;
        };
        let static_bound = self.run.known.static_bound;
        let bounded = sig.generics.get(usize::from(param.index)).is_none_or(|g| {
            g.outlives != 0
                || g.bounds
                    .iter()
                    .any(|&b| pool.trait_value(b).is_some_and(|(d, _)| d == static_bound))
        });
        if param.owner != def || bounded {
            return false;
        }
        let names = |t: Ty| {
            let mut stack = vec![t];
            let mut parts = Vec::new();
            while let Some(u) = stack.pop() {
                if !pool.has_param(u) {
                    continue;
                }
                if pool.get(u) == TyData::Param(param) {
                    return true;
                }
                parts.clear();
                pool.children(u, &mut parts);
                stack.extend_from_slice(&parts);
            }
            false
        };
        !(sig.params.iter().enumerate()).any(|(j, &(_, t))| j != k && names(t)) && !names(sig.ret)
    }
}

impl OwnCx for Env<'_> {
    fn names(&self) -> Option<hd_tir::replay::Names<'_>> {
        Some(self.tables())
    }
    fn declares_binding(&self, init: DefId, global: DefId) -> bool {
        let names = self.run.names();
        names.module_node(init) == names.module_node(global)
    }
    fn copies_collection(&self, _: Ty) -> bool {
        false
    }

    fn cold_parameter_transfers(&self, item: DefId, ty: Ty) -> bool {
        self.cold_transfers_declared(item, ty)
    }

    fn parameter_mode(&self, ty: Ty, function: bool) -> hd_tir::own::ParameterMode {
        self.parameter_mode(ty, function)
    }

    fn temporary_owner_name(&self) -> hd_base::Symbol {
        self.run.syms.intern("$temporary_owner")
    }

    fn parameter_count(&self, item: DefId) -> Option<usize> {
        self.sig(item).map(|sig| self.arity(item, sig))
    }

    fn holds_drop(&self, ty: Ty) -> Tri {
        if self.is_open(ty) {
            Tri::Maybe
        } else if self.holds_drop_value(ty) {
            Tri::Yes
        } else {
            Tri::No
        }
    }

    fn by_address(&self, ty: Ty) -> Tri {
        // A function value is one address in every instance.
        if matches!(self.run.pool.get(ty), TyData::Fn { .. }) {
            return Tri::No;
        }
        if self.is_open(ty) {
            return Tri::Maybe;
        }
        if let Some(hit) = lock(&self.run.own_types).get(ty).and_then(|f| f.by_address) {
            return hit;
        }
        let pool = &self.run.pool;
        let answer = if hd_layout::by_address(pool, self, ty).is_ok_and(|b| b) {
            Tri::Yes
        } else if self.may_widen(ty) {
            Tri::Maybe
        } else {
            Tri::No
        };
        self.ref_facts(ty);
        if let Some(f) = lock(&self.run.own_types).get_mut(ty) {
            f.by_address = Some(answer);
        }
        answer
    }

    fn own_drop(&self, ty: Ty) -> Tri {
        // Each newtype layer down to `strip`'s base, then the base: one
        // `strip_newtype` step each, as `hd_layout::newtype_layers`.
        let pool = &self.run.pool;
        let base = hd_layout::strip_newtype(pool, self, ty);
        let mut layer = ty;
        loop {
            let Some((def, args)) = pool.adt(layer) else {
                return if self.is_open(layer) {
                    Tri::Maybe
                } else {
                    Tri::No
                };
            };
            if self.has_drop(def) {
                return Tri::Yes;
            }
            if layer == base {
                return Tri::No;
            }
            let Some(inner) = self.newtype_base(def) else {
                return Tri::No;
            };
            layer = hd_mono::subst(pool, self, def, args, inner);
        }
    }

    fn function_suspends(&self, ty: Ty) -> bool {
        let pool = &self.run.pool;
        matches!(
            pool.get(pool.fn_view(ty)),
            TyData::Fn { suspends: true, .. }
        )
    }

    fn function_has_requirement_row(&self, ty: Ty) -> bool {
        let TyData::Fn { row, .. } = self.run.pool.get(self.run.pool.fn_view(ty)) else {
            return false;
        };
        let row = self.run.pool.row_data(row);
        !row.keys.is_empty() || !row.params.is_empty()
    }

    fn dynamic_receiver_may_load(&self, callee: &Callee, receiver: Ty) -> bool {
        let Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            ..
        } = *callee
        else {
            return false;
        };
        let pool = &self.run.pool;
        let TyData::Ref { inner, .. } = pool.get(receiver) else {
            return false;
        };
        if self.ref_target_or(inner) == inner && !self.is_open(inner) {
            return false;
        }
        let value = self.ref_target_or(self_ty);
        (hd_mono::dispatches_through_table(pool, self, self_ty, trait_) || self.is_open(value))
            && self.trait_method_dispatches(trait_, method)
            && self.sig(method).is_none_or(|sig| sig.generics.is_empty())
    }

    fn call_has_requirement_context(&self, callee: &Callee) -> bool {
        let chosen = self.chosen(callee);
        let instance = match chosen {
            Callee::Item { def, targs } => Some((def, targs)),
            Callee::TraitMethod { .. } => self.impl_target(&chosen),
        };
        if let Some((def, args)) = instance {
            if self.intrinsic(def).is_some() {
                return false;
            }
            // Read the call's row arguments before node() makes them open.
            // An unresolved argument may acquire keys in its instance.
            let args = self.run.pool.list_items(args);
            return self
                .generic_rows(self.generics_owner(def))
                .into_iter()
                .enumerate()
                .any(|(j, row)| {
                    row && args.get(j).is_none_or(|&t| {
                        let TyData::Row(r) = self.run.pool.get(t) else {
                            return true;
                        };
                        let r = self.run.pool.row_data(r);
                        !r.keys.is_empty() || !r.params.is_empty()
                    })
                });
        }
        // A dynamic slot packages its row's keys at the trait value's
        // arguments too. An unresolved bound or argument keeps the same
        // conditional contract until its instance selects a concrete
        // signature.
        let Callee::TraitMethod { method, targs, .. } = chosen else {
            return false;
        };
        if self.intrinsic(method).is_some() {
            return false;
        }
        let Some(sig) = self.sig(method) else {
            return self.has_requirement_row(method);
        };
        // The method's row at the trait's arguments, `Self` left out.
        let pool = &self.run.pool;
        let mut all = vec![hd_mono::class_ref(pool)];
        all.extend(pool.list_items(targs).iter().copied());
        let row = pool.intern_ty(&TyData::Row(sig.row));
        let row = match pool.get(hd_mono::subst(pool, self, method, pool.list(&all), row)) {
            TyData::Row(r) => pool.row_data(r),
            _ => pool.row_data(sig.row),
        };
        !row.keys.is_empty() || !row.params.is_empty() || hd_mono::has_row_params(self, method)
    }

    fn has_requirement_row(&self, item: DefId) -> bool {
        self.sig(item).map_or_else(
            || !self.init_keys(item).is_empty(),
            |sig| {
                !self.run.pool.row_data(sig.row).keys.is_empty()
                    || hd_mono::has_row_params(self, item)
            },
        )
    }

    fn retains_result(&self, callee: &Callee) -> bool {
        self.shared_argument(callee).is_some()
    }

    fn shared_argument(&self, callee: &Callee) -> Option<u8> {
        self.returned_loan(callee).or_else(|| {
            let Callee::Item { def, .. } = callee else {
                return None;
            };
            self.intrinsic(*def)
                .and_then(|key| hd_resolve::intrinsics::view_argument(&key))
        })
    }

    fn returned_loan(&self, callee: &Callee) -> Option<u8> {
        let chosen = self.chosen(callee);
        let node = self.callee_node(&chosen)?;
        self.return_loan_layout(node.0, node.1)
    }

    fn call_reads_storage_only(&self, callee: &Callee) -> bool {
        matches!(callee, Callee::Item { def, .. } if matches!(self.intrinsic(*def).as_deref(),
            Some("sqrt" | "ptr_offset" | "mem_string_bytes" | "mem_ref_address" | "ptr_size_of" | "ptr_align_of" | "ptr_needs_drop" | "ptr_ref" | "ptr_mut"
                | "type_id_of" | "bytes_len" | "bytes_at" | "bytes_index"
                | "bytes_index_pair" | "bytes_mismatch" | "char_scalar" | "char_from_scalar")))
    }

    fn counted(&self, ty: Ty) -> bool {
        // A generic body's open type may count in an instance.
        self.is_open(ty) || self.layout_facts(ty).0
    }

    fn may_frame_referent(&self, ty: Ty) -> bool {
        self.is_open(ty) || hd_layout::holds_local_ref(&self.run.pool, self, ty)
    }

    fn single_counted_address(&self, ty: Ty) -> bool {
        !self.is_open(ty) && hd_layout::facts::single_counted_address_type(&self.run.pool, self, ty)
    }

    fn thin_counted_reference(&self, ty: Ty) -> bool {
        !self.is_open(ty) && hd_layout::facts::thin_counted_reference_type(&self.run.pool, self, ty)
    }

    fn room_pointer(&self, b: &Body, word: u32) -> bool {
        use hd_tir::ir::{Proj, Root};
        let p = b.view(word);
        let mut ty = match p.root {
            Root::Local(l) => b.local_ty[l as usize],
            Root::Value(v) => b.ty[v as usize],
            _ => return false,
        };
        // Steps since the buffer's `ptr`: 1 at it, 2 at its `address`.
        let mut since = 0;
        let steps: Vec<Proj> = p.steps(b).collect();
        for (at, &step) in steps.iter().enumerate() {
            match (step, self.run.pool.get(ty)) {
                (Proj::Deref, TyData::Ref { inner, .. }) => (ty, since) = (inner, 0),
                (Proj::Field(field), data) => {
                    let buffer = matches!(data,
                        TyData::Adt(AdtId::Declared(def), _) if def == self.run.known.buffer);
                    since = if buffer && field == 0 {
                        1
                    } else if since == 1 {
                        2
                    } else {
                        0
                    };
                    match self.own_place_part(PlacePart {
                        ty,
                        variant: None,
                        field,
                    }) {
                        Some(next) => ty = next,
                        None => return since > 0 && at + 1 == steps.len(),
                    }
                }
                _ => return false,
            }
        }
        since > 0
    }

    fn shared_place(&self, b: &Body, word: u32) -> bool {
        use hd_tir::ir::{Proj, Root};
        let p = b.view(word);
        let mut remaining = p.steps(b).filter(|s| matches!(s, Proj::Deref)).count();
        if remaining == 0 {
            return false;
        }
        let mut ty = match p.root {
            Root::Local(l) => b.local_ty[l as usize],
            Root::Value(v) => b.ty[v as usize],
            Root::Global(_, ty) => ty,
            _ => return false,
        };
        let mut variant = None;
        for step in p.steps(b) {
            match step {
                Proj::Deref => {
                    let TyData::Ref {
                        inner,
                        mutable,
                        counted,
                    } = self.run.pool.get(ty)
                    else {
                        return false;
                    };
                    if !mutable && !counted {
                        return true;
                    }
                    remaining -= 1;
                    if remaining == 0 {
                        return false;
                    }
                    ty = inner;
                    variant = None;
                }
                Proj::Variant(v) => variant = Some(v),
                Proj::Field(field) => {
                    let Some(next) = self.own_place_part(PlacePart { ty, variant, field }) else {
                        return false;
                    };
                    ty = next;
                    variant = None;
                }
            }
        }
        false
    }

    fn reference_target(&self, ty: Ty) -> Option<Ty> {
        (!self.is_open(ty))
            .then(|| hd_layout::facts::reference_target_type(&self.run.pool, self, ty))
            .flatten()
    }

    fn trait_value_widens(&self, from: Ty, to: Ty) -> bool {
        !self.is_open(from)
            && !self.is_open(to)
            && hd_mono::trait_value_widens(&self.run.pool, self, from, to)
    }

    fn plain_reference(&self, ty: Ty) -> bool {
        !self.is_open(ty) && hd_layout::facts::plain_reference_type(&self.run.pool, self, ty)
    }

    fn plain_result(&self, callee: &Callee) -> bool {
        let Callee::Item { def, .. } = callee else {
            return false;
        };
        self.intrinsic(*def)
            .is_some_and(|key| hd_resolve::intrinsics::address_reference(&key))
    }

    fn input_transfers(&self, ty: Ty) -> bool {
        self.function_input(ty).transfer
    }

    fn pointer_ref(&self, callee: &Callee) -> bool {
        matches!(callee, Callee::Item { def, .. } if self.intrinsic(*def).as_deref() == Some("ptr_ref"))
    }

    fn wrapping_add(&self, callee: &Callee) -> bool {
        matches!(callee, Callee::Item { def, .. } if self.intrinsic(*def).as_deref() == Some("int_wrapping_add"))
    }

    fn raw_addresses(&self, callee: &Callee) -> u32 {
        let Callee::Item { def, .. } = callee else {
            return 0;
        };
        self.intrinsic(*def).map_or(0, |key| {
            u32::from(hd_resolve::intrinsics::raw_addresses(&key))
        })
    }

    fn tracked(&self, ty: Ty) -> bool {
        hd_layout::tracked(&self.run.pool, self, ty)
    }

    fn mutable_ref(&self, ty: Ty) -> bool {
        hd_layout::ref_mutable(&self.run.pool, self, ty)
    }

    fn pass(&self, callee: &Callee, k: usize, n: usize) -> Pass {
        if self
            .returned_loan(callee)
            .is_some_and(|p| usize::from(p) == k)
        {
            return Pass::Lent;
        }
        if let Some((def, ty)) = self.cold_parameter(callee, k, n) {
            return if self.cold_transfers_declared(def, ty) || self.cold_moves(ty) {
                self.value_parameter(ty)
            } else {
                Pass::Lent
            };
        }
        let chosen = self.chosen(callee);
        let callee = &chosen;
        // Release: a parameter the callee's summary lends, unless the
        // compiler supplies the code of the call (an intrinsic), whose
        // declared body is no summary of it.
        if self.run.summarizes()
            && let Some(node) = self.callee_node(callee)
            && self.intrinsic(node.0).is_none()
            && self.summary_lends(node, k)
        {
            return Pass::Lent;
        }
        // A call through a trait value lends its receiver to its slot, which
        // takes any count its concrete target owns. It lends an argument
        // too, unless the call takes
        // it (`Em::push_dyn`): an open value, whose type is
        // open in a generic method's slot or at the caller's instance, or a
        // value holding a `Drop` hook, which moves.
        // A cold method's explicit arguments use the selected mode above.
        // Its erased receiver still lends its payload through the adapter.
        // An intrinsic supplies its own ownership behavior.
        if let Callee::TraitMethod {
            method,
            self_ty,
            targs,
            choice: (ChoiceKind::TraitValue, _),
            ..
        } = callee
            && self.intrinsic(*method).is_none()
            && self.sig(*method).is_some_and(|sig| {
                sig.params.len() == n
                    && (k == 0 || !sig.suspends && self.slot_lends(*method, *self_ty, *targs, k))
            })
        {
            return Pass::Lent;
        }
        // The signature's parameters, the receiver first.
        let def = match callee {
            Callee::Item { def, .. } => *def,
            Callee::TraitMethod { method, .. } => *method,
        };
        let key = (def, hd_tir::ir::u32_of(k), hd_tir::ir::u32_of(n));
        let cached = lock(&self.run.own_params).get(&key).copied();
        let p = cached.unwrap_or_else(|| {
            let p = self.declared_pass(def, k, n);
            lock(&self.run.own_params).insert(key, p);
            p
        });
        if p != Pass::Owned {
            return p;
        }
        // A call names its instance, directly or through the impl chosen:
        // the shared instance parameter convention decides
        // (`id(&u.name)` borrows).
        let instance = match *callee {
            Callee::Item { def, targs } => Some((def, targs)),
            Callee::TraitMethod { .. } => self.impl_target(callee),
        };
        if let Some((def, targs)) = instance {
            return self.instance_pass(def, targs, k, n).unwrap_or(p);
        }
        p
    }

    fn cold_argument_transfers(&self, callee: &Callee, k: usize, n: usize) -> bool {
        self.cold_parameter(callee, k, n)
            .is_some_and(|(def, ty)| self.cold_transfers_declared(def, ty))
    }

    fn call_argument_may_own(&self, callee: &Callee, k: usize, n: usize) -> bool {
        if self
            .returned_loan(callee)
            .is_some_and(|p| usize::from(p) == k)
        {
            return false;
        }
        let chosen = self.chosen(callee);
        let target = match chosen {
            Callee::Item { def, targs } => Some((def, targs)),
            Callee::TraitMethod { .. } => self.impl_target(&chosen),
        };
        let Some((def, args)) = target else {
            return false;
        };
        if self
            .intrinsic(def)
            .is_some_and(|key| !hd_resolve::intrinsics::supplies_body(&key))
            || ProgramEnv::suspends(self, def)
            || !ProgramEnv::has_body(self, def)
        {
            return false;
        }
        let Some(sig) = self
            .sig(def)
            .filter(|s| !s.suspends && self.arity(def, s) == n && k < n)
        else {
            return false;
        };
        let ty = hd_mono::subst(&self.run.pool, self, def, args, self.param_ty(sig, k));
        ty != Ty::POISON && self.value_parameter(ty) == Pass::Owned
    }

    fn pass_value(&self, fn_ty: Ty, k: usize, n: usize) -> Pass {
        let pool = &self.run.pool;
        let TyData::Fn {
            params, suspends, ..
        } = pool.get(hd_layout::strip_newtype(pool, self, pool.fn_view(fn_ty)))
        else {
            return Pass::Lent;
        };
        let params = pool.list_items(params);
        if params.len() != n {
            // A spread transfers its tuple's native components; its count
            // carrier is retained independently by the argument packet.
            return Pass::Owned;
        }
        let ty = params[k];
        if self.copies(ty) != Tri::Yes && self.value_parameter(ty) == Pass::Owned {
            return Pass::Owned;
        }
        if suspends
            && self.function_input(params[k]).mode.pass() != Pass::Owned
            && !self.cold_moves(params[k])
        {
            return Pass::Lent;
        }
        self.function_parameter(ty)
    }

    fn function_lends_counts(&self, fn_ty: Ty, k: usize, n: usize) -> bool {
        let pool = &self.run.pool;
        let TyData::Fn { params, .. } =
            pool.get(hd_layout::strip_newtype(pool, self, pool.fn_view(fn_ty)))
        else {
            return false;
        };
        let params = pool.list_items(params);
        params.len() != n
            || params
                .get(k)
                .is_some_and(|&ty| self.is_open(ty) || self.function_parameter(ty) == Pass::Lent)
    }

    fn keeps(&self, callee: &Callee, k: usize, _: usize) -> bool {
        if self.leaves_with_nothing(callee, k) {
            return false;
        }
        // Release: a parameter the callee's summary lends, which it never
        // stores, captures or returns, unless the compiler supplies the
        // call's code (an intrinsic) or the callee suspends, whose frame
        // keeps every parameter. Read-only: no summary read is recorded.
        if self.run.summarizes()
            && let Some(node) = self.callee_node(callee)
            && self.intrinsic(node.0).is_none()
            && !ProgramEnv::suspends(self, node.0)
            && self.lent_mask(node) & (1 << k) != 0
        {
            return false;
        }
        true
    }

    fn stores_arg(&self, callee: &Callee, into: usize, from: usize) -> bool {
        let Callee::Item { def, .. } = *callee else {
            return true;
        };
        let Some(sig) = self.sig(def).filter(|s| !s.suspends) else {
            return true;
        };
        if self.intrinsic(def).is_some() {
            return true;
        }
        let pool = self.run.pool.types();
        let (Some(&(_, dest)), Some(&(_, source))) = (sig.params.get(into), sig.params.get(from))
        else {
            return true;
        };
        // Generic slots and hidden captures have dependency variables
        // beyond the written local-reference slots. Keep their existing
        // conservative relation until that full map is available here.
        if [dest, source]
            .into_iter()
            .any(|t| pool.has_param(t) || pool.has_fn(t) || pool.has_opaque(t) || pool.has_assoc(t))
        {
            return true;
        }
        let TyData::Ref {
            counted: false,
            mutable: true,
            ..
        } = pool.get(dest)
        else {
            return true;
        };
        let slots = |p: usize| {
            let start: usize = sig.params[..p]
                .iter()
                .map(|&(_, t)| pool.ref_slots(t))
                .sum();
            start..start + pool.ref_slots(sig.params[p].1)
        };
        // The outer destination reference lends the destination's own
        // storage; only its referent's slots can keep another argument.
        // Elided input slots are distinct anonymous lifetimes, not one
        // shared lifetime numbered zero (ref.dep.slot).
        slots(into).skip(1).any(|d| {
            sig.lifetimes.get(d).is_some_and(|&life| {
                life != 0 && slots(from).any(|s| sig.lifetimes.get(s) == Some(&life))
            })
        })
    }

    fn may_write(&self, callee: &Callee) -> bool {
        self.call_writes(callee).any()
    }

    fn call_writes(&self, callee: &Callee) -> hd_tir::own::memory_effects::Writes {
        use hd_tir::own::memory_effects::Writes;
        // Prove and ownership share this declaration answer. A bodyless
        // operation has no memory summary to wait for or invalidate.
        if self.call_reads(callee).is_some() {
            return Writes::default();
        }
        let node = self.callee_node(callee);
        // A cold constructor and its later poll/frame cleanup do not have
        // the same effects. Do not discharge deferred parameter writes at
        // the construction call using an ordinary body's summary.
        if node.is_some_and(|node| ProgramEnv::suspends(self, node.0)) {
            return Writes::EXTERNAL;
        }
        if let Some(all) = &self.run.summaries
            && let Some(node) = node
            && self.intrinsic(node.0).is_none()
        {
            if let Some(effects) = all.recorded.memory(self.run, node) {
                return effects;
            }
            // A generated handle factory is no body the walk owns: its
            // answer is its family body's, solved with the program's
            // summaries at the family's target type (#3119).
            if self.generated_handle(node).is_some()
                && let Some((effects, _)) = self.resolved_effects(node)
            {
                return effects;
            }
        }
        self.declared_writes(callee)
    }

    fn call_memory(&self, callee: &Callee) -> CallMemory {
        self.declared_call_memory(callee)
    }

    fn received(&self, item: DefId, k: usize, n: usize) -> Pass {
        let Some(sig) = self.sig(item) else {
            return Pass::Owned;
        };
        if sig.suspends || self.arity(item, sig) != n {
            return Pass::Owned;
        }
        self.value_parameter(self.param_ty(sig, k))
    }

    fn suspending(&self, item: DefId) -> bool {
        ProgramEnv::suspends(self, item)
    }

    fn entry_root(&self, item: DefId) -> bool {
        self.run
            .entry_roots
            .get()
            .is_some_and(|roots| roots.contains(&item))
    }

    fn param_fields(&self, callee: &Callee, k: usize, out: &mut Vec<u32>) -> bool {
        out.clear();
        let fields = self.run.summaries.as_ref().and_then(|all| {
            let node = self.callee_node(callee)?;
            all.recorded.fields(self.run, node, hd_tir::ir::u32_of(k))
        });
        fields.is_some_and(|f| {
            *out = f;
            true
        })
    }

    fn local_ref_param(&self, item: DefId, k: usize, n: usize) -> bool {
        let Some(sig) = self.sig(item).filter(|s| self.arity(item, s) == n) else {
            return false;
        };
        let pool = &self.run.pool;
        let t = self.param_ty(sig, k);
        matches!(pool.get(t), TyData::Ref { counted: false, .. })
    }

    fn in_place_struct(&self, ty: Ty) -> bool {
        let pool = &self.run.pool;
        let t = ty;
        matches!(pool.get(t), TyData::Adt(AdtId::Declared(def), _)
            if self.std_kind(def) == hd_mono::layout::StdKind::Other && self.is_struct(def))
    }

    fn struct_fields(&self, ty: Ty, out: &mut Vec<Ty>) -> bool {
        out.clear();
        if !self.in_place_struct(ty) {
            return false;
        }
        let pool = &self.run.pool;
        let Some((def, args)) = pool.adt(ty) else {
            return false;
        };
        let Some(fields) = self.data_fields(def) else {
            return false;
        };
        out.extend(
            fields
                .into_iter()
                .map(|f| hd_mono::subst(pool, self, def, args, f)),
        );
        true
    }

    fn trait_value(&self, ty: Ty) -> bool {
        let pool = &self.run.pool;
        let t = ty;
        matches!(pool.get(t), TyData::TraitValue { .. })
    }

    fn drop_parts(&self, ty: Ty, variant: Option<u32>, out: &mut Vec<Ty>) -> bool {
        out.clear();
        !self.is_open(ty)
            && hd_layout::facts::in_place_parts(&self.run.pool, self, ty, variant, out)
    }
    fn parts(&self, ty: Ty, variant: Option<u32>, out: &mut Vec<Ty>) -> bool {
        if self.is_open(ty) {
            out.clear();
            return false;
        }
        // An enum's own runtime Drop hook still runs for an empty
        // variant; its fields alone do not describe its ownership.
        if variant.is_some()
            && let TyData::Adt(AdtId::Declared(def), _) = self
                .run
                .pool
                .get(hd_layout::strip_newtype(&self.run.pool, self, ty))
            && self.has_drop(def)
        {
            out.clear();
            return false;
        }
        hd_layout::facts::in_place_parts(&self.run.pool, self, ty, variant, out)
    }

    fn empty_variants(&self, ty: Ty, out: &mut Vec<bool>) -> bool {
        out.clear();
        if self.is_open(ty)
            || matches!(
                self.run.pool.get(hd_layout::strip_newtype(&self.run.pool, self, ty)),
                TyData::Adt(AdtId::Declared(def), _) if self.has_drop(def)
            )
        {
            return true;
        }
        hd_layout::facts::in_place_empty_variants(&self.run.pool, self, ty, out, |field| {
            self.counted(field)
        });
        true
    }

    fn pool(&self) -> Option<&InternPool> {
        Some(&self.run.pool)
    }

    fn shown(&self, ty: Ty) -> String {
        hd_mono::shown_type(&self.run.pool, self, ty)
    }

    fn summarizes(&self) -> bool {
        self.run.summarizes()
    }

    fn holds_coll(&self, _: Ty) -> bool {
        false
    }

    fn holds_ref(&self, ty: Ty) -> bool {
        self.ref_facts(ty).holds
    }

    fn function_value(&self, ty: Ty) -> bool {
        matches!(
            self.run.pool.get(ty),
            TyData::Fn { .. } | TyData::Closure { .. }
        )
    }

    fn closure_object(&self, ty: Ty) -> bool {
        // A closure's own type is laid out as its tuple once its creator is
        // owned (`Env::closure_repr`), which these passes run before: only
        // a `Closure` of a function type is surely an object.
        matches!(self.run.pool.get(ty), TyData::Fn { .. })
    }

    fn lends(&self, from: Ty, to: Ty) -> bool {
        !self.is_open(from)
            && !self.is_open(to)
            && hd_layout::facts::lending_types(&self.run.pool, self, from, to)
    }

    fn holds_local_ref(&self, ty: Ty) -> bool {
        self.ref_facts(ty).local
    }

    fn holds_suspension(&self, ty: Ty) -> bool {
        self.ref_facts(ty).suspension
    }

    fn counted_refs_only(&self, ty: Ty) -> bool {
        // A type of counted references: what `holds_ref` finds with each
        // counted `Ref` taken out holds none.
        let f = self.ref_facts(ty);
        f.only_counted && f.counted
    }

    fn copies(&self, ty: Ty) -> Tri {
        let run = self.run.layout_key;
        if let Some(known) = thread_facts(run, |f| f.copies.get(&ty).copied()) {
            return known;
        }
        let answer = self.copies_in_run(ty);
        thread_facts(run, |f| f.copies.insert(ty, answer));
        answer
    }
}

impl Env<'_> {
    fn checked_dead_access(&self, b: &Body, word: u32) -> bool {
        use hd_tir::ir::{Proj, Root};
        let p = b.view(word);
        let mut ty = match p.root {
            Root::Local(l) => b.local_ty[l as usize],
            Root::Value(v) => b.ty[v as usize],
            Root::Global(_, ty) => ty,
            _ => return true,
        };
        let mut variant = None;
        for step in p.steps(b) {
            match step {
                Proj::Deref => {
                    let TyData::Ref { inner, counted, .. } = self.run.pool.get(ty) else {
                        return true;
                    };
                    if counted {
                        return true;
                    }
                    ty = inner;
                    variant = None;
                }
                Proj::Variant(v) => variant = Some(v),
                Proj::Field(field) => {
                    let Some(next) = self.own_place_part(PlacePart { ty, variant, field }) else {
                        return true;
                    };
                    ty = next;
                    variant = None;
                }
            }
        }
        false
    }

    /// Runs `f` in the ownership view: as ownership work ([`OwnWork`]),
    /// over the run's layout cache, never a link's
    /// ([`hd_layout::cached_apart_for_run`]). The run memoizes the policy
    /// the passes and emission share (a parameter's mode, a function
    /// input, a type's counted and drop facts, a return loan) once per
    /// type, for every caller; each answer is made here, so it is the
    /// passes' answer whether they or a link asked first. A closure's own
    /// type is its signature's function value here and its tuple in a
    /// link (`Env::closure_repr`), so an answer a link made first gave
    /// emission another convention than the body's passes had (#2641).
    /// Cost: O(1) in ownership work, else a swap of the thread's layout
    /// caches per memo miss.
    pub(super) fn owning<R>(&self, f: impl FnOnce() -> R) -> R {
        let _work = OwnWork::enter();
        hd_layout::cached_apart_for_run(self.run.layout_key, f)
    }

    /// Whether a value of `t` holds a `std.rt.Drop` value
    /// ([`hd_layout::holds_drop_in`]), over the run's memo: the growing
    /// types of many bodies (`W^i` in the instance for level `i` of a
    /// generic nest) cost each new type once, not its depth (#1912).
    pub(crate) fn holds_drop_value(&self, t: Ty) -> bool {
        let run = self.run.layout_key;
        if let Some(known) = thread_facts(run, |f| f.drops.get(&t).copied()) {
            return known;
        }
        let answer = self.owning(|| {
            let mut memo = lock(&self.run.drop_types);
            hd_layout::holds_drop_in(&self.run.pool, self, t, &mut memo)
        });
        thread_facts(run, |f| f.drops.insert(t, answer));
        answer
    }

    /// [`OwnCx::copies`] from the run's memo, under its lock.
    fn copies_in_run(&self, ty: Ty) -> Tri {
        let mut query = lock(&self.run.copy_types);
        let CopyFacts { memo, normal } = &mut *query;
        let mut answered = Vec::new();
        let answer = hd_check::copy_answer(
            self.run.pool.types(),
            &|d| self.p.items.get(d),
            self.run.known.copy,
            ty,
            &mut |t| {
                normal
                    .normalize(self.run.pool.types(), self.impls, t)
                    .unwrap_or(t)
            },
            &mut |t| {
                memo.get(&t).copied().or_else(|| {
                    self.run
                        .memo
                        .copy_blocker(t)
                        .filter(|blocker| {
                            blocker.is_none_or(|t| {
                                !matches!(self.run.pool.get(t), TyData::Ref { counted: false, .. })
                            })
                        })
                        .map(|blocker| hd_check::CopyAnswer {
                            blocker,
                            open: false,
                        })
                })
            },
            &mut |t, answer| answered.push((t, answer)),
        );
        memo.extend(answered);
        memo.insert(ty, answer);
        match answer.blocker {
            None => Tri::Yes,
            Some(t)
                if matches!(
                    self.run.pool.get(t),
                    TyData::Param(_) | TyData::Assoc { .. }
                ) =>
            {
                Tri::Maybe
            }
            Some(_) => Tri::No,
        }
    }
}

/// Internal calls compose as read-only only when every generated factory
/// has no external write. Each helper's TIR is inspected once; no recursive
/// query or fixpoint is needed for this conservative group proof.
pub fn read_only_factories(
    pool: &hd_types::InternPool,
    target: Ty,
    bodies: &[Body],
    index: &HashMap<DefId, usize>,
    external_writes: &dyn Fn(&Callee) -> bool,
) -> bool {
    bodies
        .iter()
        .filter(|body| body.kind == hd_tir::ir::BodyKind::Handle)
        .all(|body| {
            let internal = |callee: &Callee| {
                matches!(*callee, Callee::Item { def, targs }
                if index.get(&def).is_some_and(|&i| bodies[i].kind == hd_tir::ir::BodyKind::Handle)
                    && pool.list_items(targs).first() == Some(&target))
            };
            let policy = |callee: &Callee| !internal(callee) && external_writes(callee);
            let structural = hd_tir::own::EffectIndex::new(body);
            let effects = hd_tir::own::WriteEffects::indexed(body, &structural);
            let writes = effects.in_range(0..body.len(), &policy);
            !writes
        })
}

/// The run's layout memo (`Run::own_types`): one [`TypeFacts`] per type,
/// in a table indexed by the type's id, as Cranelift's `SecondaryMap`
/// keeps a fact per entity. The ownership passes ask a fact of a value's
/// type at each instruction they visit, so a question is one index, not a
/// hash. A body-local type (`Ty::is_local`), which no pool index names,
/// keeps its entry in a map.
#[derive(Debug, Default)]
pub struct TypeTable {
    pub global: Vec<Option<TypeFacts>>,
    pub local: HashMap<Ty, TypeFacts>,
}

impl TypeTable {
    #[must_use]
    pub fn get(&self, t: Ty) -> Option<&TypeFacts> {
        if t.is_local() {
            self.local.get(&t)
        } else {
            self.global.get(index(t))?.as_ref()
        }
    }

    pub fn get_mut(&mut self, t: Ty) -> Option<&mut TypeFacts> {
        if t.is_local() {
            self.local.get_mut(&t)
        } else {
            self.global.get_mut(index(t))?.as_mut()
        }
    }

    /// A part's reference facts, made before the type that holds it
    /// ([`ref_facts`]); a part without an entry would be a bug, and gets
    /// the facts that claim least: it may hold any reference.
    fn part_refs(&self, t: Ty) -> RefFacts {
        debug_assert!(self.contains(t), "a part's entry is made first");
        self.get(t).map_or(
            RefFacts {
                holds: true,
                only_counted: false,
                counted: false,
                local: true,
                suspension: true,
            },
            |f| f.refs,
        )
    }

    #[must_use]
    pub fn contains(&self, t: Ty) -> bool {
        self.get(t).is_some()
    }

    pub fn insert(&mut self, t: Ty, facts: TypeFacts) {
        if t.is_local() {
            self.local.insert(t, facts);
            return;
        }
        let i = index(t);
        if i >= self.global.len() {
            // Doubling growth: amortized O(1) per entry.
            self.global.resize((i + 1).max(2 * self.global.len()), None);
        }
        self.global[i] = Some(facts);
    }
}

/// A pool type's index in [`TypeTable`].
fn index(t: Ty) -> usize {
    // A `u32` id fits `usize` on hd's 32- and 64-bit hosts, as
    // `hd_base`'s `idx` reads its ids.
    t.0 as usize
}

/// One type's entry in the run's layout memo (`Run::own_types`), keyed by
/// type id: what the ownership passes ask of the type's layout. The
/// reference facts are filled when the entry is made, from its parts'
/// entries; the counted facts the first time a pass asks them of a type
/// that names no parameter ([`Env::layout_facts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeFacts {
    pub refs: RefFacts,
    /// Whether it holds a counted leaf, and its reference ownership.
    pub layout: Option<(bool, Option<bool>)>,
    pub mode: Option<hd_tir::own::ParameterMode>,
    pub function_input: Option<hd_tir::own::FunctionInput>,
    pub collection: Option<bool>,
    /// Whether it may live by address in the link ([`OwnCx::by_address`]).
    pub by_address: Option<Tri>,
}

/// The references a value of a type may hold, from its own kind and its
/// parts' facts ([`ref_facts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefFacts {
    /// It may hold a reference ([`OwnCx::holds_ref`]): a reference type, a
    /// trait value, a function value, which may hold the references its
    /// closure captured, a `Ptr[T]`, whose address `as_ref` makes a
    /// reference of, so a `Ptr` read from what a reference reaches lives
    /// on what it reaches, or a type whose arguments or parts are one. A
    /// type parameter's value may hold a local reference
    /// (`ref.generic.local`), but never one into a local of the body that
    /// holds it: no expression makes a `T` from that body's storage
    /// (`ref.generic.body`), so for frame locals it holds none.
    pub holds: bool,
    /// Every reference it may hold is a counted `Ref`: no local `Ref`,
    /// trait value, function value, `Ptr` or type parameter.
    pub only_counted: bool,
    /// It holds a counted `Ref` ([`OwnCx::counted_refs_only`] with
    /// `only_counted`).
    pub counted: bool,
    /// It may hold a local reference ([`OwnCx::holds_local_ref`]): `holds`
    /// but for a function value, which never captures one
    /// (`ref.local.escape.fn-capture`) or returns one without a source
    /// (`ref.local.escape.fn-value-result`), and for a counted `Ref`.
    pub local: bool,
    /// It may hold a suspension, a `Suspend[R]`
    /// ([`OwnCx::holds_suspension`]): a value that holds every reference
    /// its call's arguments held (`ref.dep.suspension`), which its type
    /// does not show. Its references are not all counted.
    pub suspension: bool,
}

impl RefFacts {
    /// A type that holds no reference and nothing open.
    pub const NONE: Self = Self {
        holds: false,
        only_counted: true,
        counted: false,
        local: false,
        suspension: false,
    };

    /// The facts of a value holding values of `self` and of `other`.
    fn and(self, other: Self) -> Self {
        Self {
            holds: self.holds || other.holds,
            only_counted: self.only_counted && other.only_counted,
            counted: self.counted || other.counted,
            local: self.local || other.local,
            suspension: self.suspension || other.suspension,
        }
    }
}

/// The types whose facts make `t`'s ([`ref_facts`]): a type's arguments,
/// a tuple's members and rest, a union's members. A reference's referent
/// is not one: the reference alone decides.
fn ref_parts(pool: &hd_types::InternPool, t: Ty, out: &mut Vec<Ty>) {
    if let TyData::Adt(_, args) = pool.get(t) {
        out.extend(pool.list_items(args));
    }
}

/// `t`'s reference facts from its kind and its parts' facts, which `part`
/// reads.
fn ref_facts_of(
    pool: &hd_types::InternPool,
    (ptr, suspend): (DefId, DefId),
    t: Ty,
    part: &dyn Fn(Ty) -> RefFacts,
) -> RefFacts {
    let all = |ts: &[Ty]| ts.iter().fold(RefFacts::NONE, |f, &u| f.and(part(u)));
    match pool.get(t) {
        TyData::Ref { counted: true, .. } => RefFacts {
            holds: true,
            only_counted: true,
            counted: true,
            ..RefFacts::NONE
        },
        TyData::Fn { .. } => RefFacts {
            holds: true,
            only_counted: false,
            ..RefFacts::NONE
        },
        TyData::Ref { .. } | TyData::TraitValue { .. } | TyData::Closure { .. } => RefFacts {
            holds: true,
            only_counted: false,
            local: true,
            ..RefFacts::NONE
        },
        TyData::Adt(AdtId::Declared(def), args) if def == suspend => RefFacts {
            only_counted: false,
            suspension: true,
            ..all(pool.list_items(args))
        },
        TyData::Adt(AdtId::Declared(def), args) if def == ptr => RefFacts {
            holds: true,
            only_counted: false,
            local: true,
            ..all(pool.list_items(args))
        },
        TyData::Adt(_, l) => all(pool.list_items(l)),

        TyData::Param(..) => RefFacts {
            only_counted: false,
            local: true,
            ..RefFacts::NONE
        },
        _ => RefFacts::NONE,
    }
}

/// `t`'s reference facts, from the run's layout memo `memo`: each type
/// without an entry gets one from its parts' entries, which an explicit
/// stack makes first. Cost: one probe of `memo` for a type with an entry;
/// otherwise one entry per distinct type not yet in it, each made from
/// its direct parts, with no native recursion. A type that doubles at each
/// level, `(D, D)` over `n` aliases, costs `n` entries, not its `2^n`
/// leaves.
/// `holders` are `Ptr` and `Suspend`, which hold more than their
/// arguments show.
pub fn ref_facts(
    pool: &hd_types::InternPool,
    holders: (DefId, DefId),
    t: Ty,
    memo: &mut TypeTable,
) -> RefFacts {
    crate::work::layout_probe();
    if let Some(f) = memo.get(t) {
        return f.refs;
    }
    let mut stack = vec![(t, false)];
    let mut parts = Vec::new();
    // The bottom of the stack, `(t, true)`, is popped last, and `t` is no
    // part of itself: the last entry made is `t`'s.
    let mut refs = RefFacts::NONE;
    while let Some((u, ready)) = stack.pop() {
        if memo.contains(u) {
            continue;
        }
        if !ready {
            parts.clear();
            ref_parts(pool, u, &mut parts);
            stack.push((u, true));
            stack.extend(
                parts
                    .iter()
                    .filter(|&&p| !memo.contains(p))
                    .map(|&p| (p, false)),
            );
            continue;
        }
        crate::work::layout_probe();
        // Each part's entry is made before `u` is ready.
        refs = ref_facts_of(pool, holders, u, &|p| memo.part_refs(p));
        memo.insert(
            u,
            TypeFacts {
                refs,
                layout: None,
                mode: None,
                function_input: None,
                collection: None,
                by_address: None,
            },
        );
    }
    refs
}

impl Env<'_> {
    /// How many value parameters a body of `def` has: its signature's, and
    /// the hidden call-site record of a `@track_caller` function that reads
    /// it (`fn.caller.site-argument`), which each call passes after the written
    /// arguments. Cost: one item lookup.
    fn arity(&self, def: DefId, sig: &hd_resolve::FnSig) -> usize {
        let hidden = self
            .p
            .items
            .get(def)
            .and_then(hd_resolve::Item::fn_attrs)
            .is_some_and(hd_resolve::FnAttrs::takes_site);
        sig.params.len() + usize::from(hidden)
    }

    /// The declared type of value parameter `k` of a body with signature
    /// `sig`, as the backend reads it: past the written ones, the hidden
    /// call-site record, a `string`.
    fn param_ty(&self, sig: &hd_resolve::FnSig, k: usize) -> Ty {
        sig.params.get(k).map_or(Ty::STRING, |&(_, t)| self.low(t))
    }

    /// Whether `t` names a type parameter, an associated type or an opaque
    /// type, which an instance decides.
    fn is_open(&self, t: Ty) -> bool {
        let types = self.run.pool.types();
        types.has_param(t) || types.has_assoc(t) || types.has_opaque(t)
    }

    /// [`OwnCx::pass`] of parameter `k` of `def` called with `n`
    /// arguments, from its declaration. A body without a signature (a
    /// module's init) is never called.
    fn declared_pass(&self, def: DefId, k: usize, n: usize) -> Pass {
        let Some(sig) = self.sig(def) else {
            return Pass::Lent;
        };
        // Cold calls transfer Drop values and parameters with the
        // selected owned convention. An open parameter may become a
        // Drop value. A call of an
        // `@intrinsic` function, which the backend lowers in place and
        // which counts whatever it keeps itself (`Em::intrinsic`), unless
        // it takes over its argument ([`OWNING_INTRINSICS`]). An intrinsic
        // whose code the compiler supplies as an ordinary body
        // (`hd_resolve::intrinsics::supplies_body`) is called as that body:
        // by its declared parameters, so a value the body consumes moves
        // in. Lending it instead made the backend copy the argument into
        // the owned parameter, which a unique value cannot be.
        if self.arity(def, sig) != n {
            return Pass::Lent;
        }
        if sig.suspends {
            let ty = self.param_ty(sig, k);
            if !self.cold_moves(ty) && !self.cold_transfers_declared(def, ty) {
                return Pass::Lent;
            }
        }
        // A host intrinsic's leaf frame keeps its arguments until its first
        // poll reads them, as a cold call's frame does: it takes a Drop
        // value, which has no count to retain, and retains the rest.
        if let Some(key) = self.intrinsic(def)
            && hd_resolve::intrinsics::crosses_host(&key)
        {
            let ty = self.param_ty(sig, k);
            return if self.cold_moves(ty) {
                self.value_parameter(ty)
            } else {
                Pass::Lent
            };
        }
        if let Some(key) = self.intrinsic(def)
            && !OWNING_INTRINSICS.contains(&key.as_str())
            && !hd_resolve::intrinsics::supplies_body(&key)
        {
            return Pass::Lent;
        }
        // The declared type decides, unsubstituted: substituting would read
        // the callee's generics, which a default body's owner keeps in its
        // body, and the passes read no other body.
        self.value_parameter(self.param_ty(sig, k))
    }

    /// What a reference type `t` refers to, or `t` itself.
    fn ref_target_or(&self, t: Ty) -> Ty {
        match self.run.pool.get(t) {
            TyData::Ref { inner, .. } => inner,
            _ => t,
        }
    }

    /// `callee` with a bound's call at a closed receiver chosen as the
    /// backend's collection chooses it: a trait value dispatches through
    /// its table, and any other receiver runs its impl. A derive's instance
    /// and a generic instance at a trait value keep such calls.
    fn chosen(&self, callee: &Callee) -> Callee {
        let mut out = callee.clone();
        if let Callee::TraitMethod {
            trait_,
            self_ty,
            targs,
            choice: choice @ (ChoiceKind::Bound, _),
            ..
        } = &mut out
        {
            if hd_mono::dispatches_through_table(&self.run.pool, self, *self_ty, *trait_) {
                *choice = (ChoiceKind::TraitValue, 0);
            } else if let Some(d) = OptEnv::select_impl(self, *trait_, *self_ty, *targs) {
                *choice = (ChoiceKind::Impl, d.raw());
            }
        }
        // A derived newtype impl forwards to its base's, which runs.
        while let Callee::TraitMethod {
            trait_,
            self_ty,
            targs,
            choice: choice @ (ChoiceKind::Impl, _),
            ..
        } = &mut out
            && self.is_derived_newtype_impl(DefId::from_raw(choice.1))
        {
            let base = hd_mono::layout::strip_newtype(&self.run.pool, self, *self_ty);
            let Some(d) = (base != *self_ty)
                .then(|| OptEnv::select_impl(self, *trait_, base, *targs))
                .flatten()
            else {
                break;
            };
            *self_ty = base;
            *choice = (ChoiceKind::Impl, d.raw());
        }
        out
    }

    /// [`OwnCx::pass`] of parameter `k` of instance `(def, targs)`: its
    /// declared type substituted as the backend substitutes a callee's
    /// parameters (`hd_mono::subst`, which maps a default body's types to
    /// its owner's generics). `None` while it stays open (the caller's own
    /// generics, in a generic body that serves several instances), for a
    /// suspending callee, whose frame keeps its arguments, and for an
    /// intrinsic.
    fn instance_pass(&self, def: DefId, targs: TyList, k: usize, n: usize) -> Option<Pass> {
        if self.intrinsic(def).is_some() || ProgramEnv::suspends(self, def) {
            return None;
        }
        let sig = self.sig(def)?;
        if sig.suspends || self.arity(def, sig) != n {
            return None;
        }
        let t = hd_mono::subst(&self.run.pool, self, def, targs, self.param_ty(sig, k));
        (t != Ty::POISON && !self.is_open(t)).then(|| self.value_parameter(t))
    }

    /// Whether a call through a trait value lends argument `k > 0` to the
    /// slot of `method`: see [`OwnCx::pass`].
    fn slot_lends(&self, method: DefId, self_ty: Ty, targs: TyList, k: usize) -> bool {
        let pool = &self.run.pool;
        let self_value = self.ref_target_or(self_ty);
        let items = pool.list_items(targs);
        self.sig(method).is_some_and(|sig| {
            let all = pool.list(&[&[self_value], items].concat());
            let t = hd_mono::subst(pool, self, method, all, self.low(sig.params[k].1));
            t != Ty::POISON && !self.is_open(t) && !self.holds_drop_value(t)
        })
    }

    /// How a parameter of declared type `t` takes its argument: owned when
    /// it is a value, or may be one in an instance (a type parameter, an
    /// associated type, a newtype over a type parameter); lent when it is
    /// a local reference or holds nothing counted. Counted `*` references
    /// are owned values too. Instance substitution preserves borrowing for
    /// local `&` references and counting nothing for uncounted values.
    pub(super) fn value_parameter(&self, t: Ty) -> Pass {
        self.parameter_mode(t, false).pass()
    }

    /// Function values lend Copy inputs and the existing reference-variance
    /// inputs (`hd_layout::holds_thin_ref`). Adapters and closure entry
    /// acquire any count their concrete body owns. Other inputs keep their
    /// ownership transfer, including noncopy resources.
    pub(super) fn function_parameter(&self, t: Ty) -> Pass {
        self.parameter_mode(t, true).pass()
    }

    /// One ownership policy for passes and emission; layout supplies facts,
    /// not another decision. A local reference still lends its reads even
    /// when its physical representation has no counted leaf.
    pub(super) fn parameter_mode(&self, t: Ty, function: bool) -> hd_tir::own::ParameterMode {
        if function {
            return self.function_input(t).mode;
        }
        if let Some(hit) = lock(&self.run.own_types).get(t).and_then(|f| f.mode) {
            return hit;
        }
        let answer = self.classify_parameter(t, false);
        self.ref_facts(t);
        if let Some(f) = lock(&self.run.own_types).get_mut(t) {
            f.mode = Some(answer);
        }
        answer
    }

    /// Freeze the function-value ABI once per type. Only concrete types ask
    /// layout for the thin-reference fact; open generic bodies do not lay out
    /// their unused values. Native transfer uses the erased representation,
    /// as the physical ABI did before this record was shared.
    pub(super) fn function_input(&self, t: Ty) -> hd_tir::own::FunctionInput {
        use hd_tir::own::FunctionInput;
        if let Some(hit) = lock(&self.run.own_types)
            .get(t)
            .and_then(|f| f.function_input)
        {
            return hit;
        }
        let answer = self.owning(|| {
            let physical = hd_layout::strip_newtype(&self.run.pool, self, t);
            FunctionInput {
                mode: self.classify_parameter(t, true),
                transfer: !matches!(self.run.pool.get(physical), TyData::Ref { .. })
                    && self.copies(physical) != Tri::Yes,
                thin: hd_layout::holds_thin_ref(&self.run.pool, self, physical),
            }
        });
        self.ref_facts(t);
        if let Some(f) = lock(&self.run.own_types).get_mut(t) {
            f.function_input = Some(answer);
        }
        answer
    }

    fn classify_parameter(&self, t: Ty, function: bool) -> hd_tir::own::ParameterMode {
        use hd_tir::own::ParameterMode as Mode;
        let (counted, reference) = match self.run.pool.get(t) {
            TyData::Ref { counted, .. } => (counted, Some(counted)),
            _ if self.is_open(t) => (true, None),
            _ => self.layout_facts(t),
        };
        if reference == Some(false) || function && reference.is_some() {
            Mode::Lent
        } else if !counted {
            Mode::Uncounted
        } else if function
            && (self.copies(t) == Tri::Yes
                || !self.is_open(t) && hd_layout::holds_thin_ref(&self.run.pool, self, t))
        {
            Mode::Lent
        } else {
            Mode::Owned
        }
    }

    /// The selected parameter representation decides the cold entry mode.
    /// Local references retain their borrowed convention. Counted values
    /// arrive owned at the constructor and at a fused fresh entry.
    pub(super) fn cold_transfers_declared(&self, def: DefId, ty: Ty) -> bool {
        if !ProgramEnv::suspends(self, def) || self.intrinsic(def).is_some() {
            return false;
        }
        self.value_parameter(ty) == Pass::Owned && !self.holds_drop_value(ty)
    }

    /// The same selected signature used by direct emission and a trait slot.
    /// A dynamic receiver lends its erased payload through the slot bridge.
    fn cold_parameter(&self, callee: &Callee, k: usize, n: usize) -> Option<(DefId, Ty)> {
        let declared = match callee {
            Callee::Item { def, .. } => *def,
            Callee::TraitMethod { method, .. } => *method,
        };
        if !self.sig(declared)?.suspends {
            return None;
        }
        let key = callee.words();
        let cached = lock(&self.run.own_cold).get(&key).copied();
        let signature = if let Some(signature) = cached {
            signature
        } else {
            let signature = (|| {
                let chosen = self.chosen(callee);
                let (def, args, dynamic) = match chosen {
                    Callee::Item { def, targs } => (def, targs, false),
                    Callee::TraitMethod {
                        method,
                        self_ty,
                        targs,
                        choice: (ChoiceKind::TraitValue, _),
                        ..
                    } => {
                        let args = self
                            .run
                            .pool
                            .list(&[&[self_ty], self.run.pool.list_items(targs)].concat());
                        (method, args, true)
                    }
                    Callee::TraitMethod { .. } => {
                        let (def, args) = self.impl_target(&chosen)?;
                        (def, args, false)
                    }
                };
                let sig = self.sig(def).filter(|sig| sig.suspends)?;
                let mut substitutions = HashMap::default();
                let params: Vec<_> = sig
                    .params
                    .iter()
                    .map(|p| {
                        let ty = self.low(p.1);
                        *substitutions
                            .entry(ty)
                            .or_insert_with(|| hd_mono::subst(&self.run.pool, self, def, args, ty))
                    })
                    .collect();
                Some(ColdSignature {
                    item: def,
                    params: self.run.pool.list(&params),
                    dynamic_receiver: dynamic,
                })
            })();
            lock(&self.run.own_cold).insert(key, signature);
            signature
        };
        let signature = signature?;
        let params = self.run.pool.list_items(signature.params);
        if params.len() != n || signature.dynamic_receiver && k == 0 {
            return None;
        }
        params.get(k).copied().map(|ty| (signature.item, ty))
    }

    /// The borrowed cold convention still transfers inline Drop
    /// values. An open value parameter may become one at instantiation.
    /// The walk follows the types `t` holds by value, as the backend lays
    /// them out (`hd_layout::facts::value_part_types`): tuple and union
    /// members, struct fields, and every value enum's payloads, `Option`'s
    /// as any other's. A self-recursive enum's cell, a list or a map is a
    /// counted object the frame retains by its count.
    ///
    /// Cost: one visit per distinct type held by value, with a worklist.
    fn cold_moves(&self, t: Ty) -> bool {
        let pool = &self.run.pool;
        let mut seen = hd_base::HashSet::default();
        let mut work = vec![t];
        while let Some(t) = work.pop() {
            let t = hd_layout::strip_newtype(pool, self, t);
            if !seen.insert(t) {
                continue;
            }
            if self.holds_drop_value(t) {
                return true;
            }
            match pool.get(t) {
                // Copy-bound arguments may be lent to the constructor.
                // Only a parameter without a Copy bound needs a possible ownership transfer.
                TyData::Param(_) if self.copies(t) != Tri::Yes => return true,
                TyData::Assoc { .. } | TyData::Opaque { .. } => return true,
                _ => work.extend(hd_layout::facts::value_part_types(pool, self, t)),
            }
        }
        false
    }

    /// Whether a value of type `t`, which names no parameter, holds a
    /// counted leaf, and its reference ownership (None for a value, false
    /// for a local loan, true for a counted reference): one normalized kind
    /// query per distinct type, with constant-time warm lookup.
    fn layout_facts(&self, t: Ty) -> (bool, Option<bool>) {
        crate::work::layout_probe();
        if let Some(facts) = known_facts(self.run.layout_key, t).and_then(|f| f.layout) {
            return facts;
        }
        let entry = lock(&self.run.own_types).get(t).copied();
        if let Some(facts) = entry.and_then(|f| {
            keep_facts(self.run.layout_key, t, f);
            f.layout
        }) {
            return facts;
        }
        // The backend's queries may ask this run's other facts: no lock
        // is held across them.
        let pool = &self.run.pool;
        let facts = self.owning(|| {
            (
                hd_layout::facts::counted_type(pool, self, t),
                hd_layout::facts::reference_ownership(pool, self, t),
            )
        });
        let mut memo = lock(&self.run.own_types);
        ref_facts(pool, self.holders(), t, &mut memo);
        if let Some(entry) = memo.get_mut(t) {
            entry.layout = Some(facts);
            keep_facts(self.run.layout_key, t, *entry);
        }
        facts
    }

    /// Whether a value of `t` may live by address in the link though not
    /// in this run (#2535). The link lays out each closure's own type held
    /// by value as the tuple of its code and captures
    /// (`LayoutEnv::closure_repr`); ownership work sees its signature's
    /// function value, one address (#2485). So this bounds the link's
    /// scalars: this run's count, plus per closure held by value each
    /// capture's bound, at least one (a shared capture is its cell's
    /// address), and one more for the loan counter the ownership passes
    /// may add (`own::loans`). A generic item's closure keeps its
    /// function value in the link too. Cost: one visit per distinct type
    /// held by value that holds a function type, on an explicit stack.
    fn may_widen(&self, t: Ty) -> bool {
        let (pool, types) = (&self.run.pool, self.run.pool.types());
        let past = hd_layout::INDIRECT + 1;
        let own = |u: Ty| hd_layout::layout(pool, self, u).map_or(past, |l| l.scalars as usize);
        let closure = |u: Ty| match pool.get(u) {
            TyData::Closure { args, captures, .. } if args == TyList::EMPTY => Some(captures),
            _ => None,
        };
        let parts = |u: Ty| match closure(u) {
            Some(captures) => pool.list_items(captures).to_vec(),
            None => hd_layout::value_parts(pool, self, hd_layout::strip_newtype(pool, self, u)),
        };
        // Per type, the scalars its closures add in the link, saturated.
        let mut extra: HashMap<Ty, usize> = HashMap::default();
        let mut open = hd_base::HashSet::default();
        let mut stack = vec![(t, false)];
        while let Some((u, ready)) = stack.pop() {
            if extra.contains_key(&u) {
                continue;
            }
            if !types.has_fn(u) {
                extra.insert(u, 0);
                continue;
            }
            let ps = parts(u);
            if !ready {
                // A part met again while open is a cell's (a recursive
                // closure's own binding): its address adds nothing.
                open.insert(u);
                stack.push((u, true));
                stack.extend(
                    ps.into_iter()
                        .filter(|p| !open.contains(p))
                        .map(|p| (p, false)),
                );
                continue;
            }
            let of = |p: &Ty| extra.get(p).copied().unwrap_or(0);
            let added = match closure(u) {
                Some(_) => ps.iter().fold(0usize, |n, c| {
                    n.saturating_add(own(*c).saturating_add(of(c)).max(1) + 1)
                }),
                None => ps.iter().fold(0usize, |n, p| n.saturating_add(of(p))),
            };
            open.remove(&u);
            extra.insert(u, added.min(past));
        }
        own(t).saturating_add(extra.get(&t).copied().unwrap_or(0)) >= past
    }

    /// The types [`ref_facts`] reads by their definition: `Ptr` and
    /// `Suspend`.
    fn holders(&self) -> (DefId, DefId) {
        (self.run.known.ptr, self.run.known.suspend)
    }

    /// `t`'s reference facts from the run's layout memo ([`ref_facts`]).
    pub fn ref_facts(&self, t: Ty) -> RefFacts {
        if let Some(f) = known_facts(self.run.layout_key, t) {
            crate::work::layout_probe();
            return f.refs;
        }
        let mut memo = lock(&self.run.own_types);
        let refs = ref_facts(&self.run.pool, self.holders(), t, &mut memo);
        if let Some(&entry) = memo.get(t) {
            keep_facts(self.run.layout_key, t, entry);
        }
        refs
    }

    /// Runs the ownership passes over `body`, then, in checked and debug
    /// builds, verifies their output and the elaborated form's contract; with
    /// `summarize`, also returns the body's summary
    /// (`hd_tir::own::summary`) and its parameter fields. A build that
    /// does not verify pays one flag test for each.
    pub(super) fn own_passes(&self, mut body: Body, summarize: bool) -> StageResult<Passed> {
        // Each instruction names itself until the passes renumber the
        // body, the inliner's copies their call: the line table's anchors
        // stay the `check` entry's.
        if body.anchors.is_empty() {
            body.anchors = (0..hd_tir::ir::u32_of(body.len())).collect();
        }
        self.root_across_pure_calls(&mut body);
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        test_hooks::metadata::verify_checked_variants(&self.run.armed, self, &body);
        let returns = summarize
            .then(|| hd_tir::own::returned_param(&body))
            .flatten();
        if let Some(decided) = self.own_in_stage(&mut body, summarize, returns)? {
            if !decided.uncopied.is_empty() {
                self.uncopied(&body, &decided.uncopied)?;
            }
            return Ok(Passed {
                body: self.lowered(body)?,
                summary: decided.summary,
                relies: decided.relies,
                fields: summarize.then_some(decided.fields),
            });
        }
        // A body's passes never run another's; the tables are taken out
        // anyway, so a nested run would only start from empty ones. They
        // are only reused allocations: what a caller needs of them is
        // read here, before they go back (#3303).
        let mut scratch = SCRATCH.with(RefCell::take);
        // Each type's layout once per run on this thread, not once per
        // body or per query of it; in the ownership view, even for a body
        // a link generates ([`Env::owning`]).
        let gates = self.run.gates;
        let census = gates.runs(Step::Census);
        let mut decided = None;
        let (refused, summary) = self.owning(|| {
            let _targets = Targets::enter();
            let refused = hd_tir::own::run(&mut body, self, &mut scratch);
            if census && refused.is_ok() {
                decided = Some(hd_tir::own::census::Census::of(&body));
            }
            let summary = (summarize && refused.is_ok())
                .then(|| hd_tir::own::summary(&body, self, &scratch, returns))
                .flatten();
            let release = gates.reads(Step::Prove, Flag(flags::RELEASE_PROOFS));
            let refused = refused.and_then(|()| hd_opt::prove::run(&mut body, self, release));
            // After the proofs, which read a conditional step as written.
            let refused = refused.and_then(|()| {
                if gates.runs(Step::Select) {
                    let wraps = gates.reads(Step::Select, Release);
                    pass(
                        || Some(self.tables()),
                        "select",
                        &mut body,
                        |body, rec| {
                            rec.given("wraps", wraps);
                            hd_opt::select::run(body, wraps, self.run.pool.target())
                        },
                    )?;
                }
                Ok(())
            });
            (refused, summary)
        });
        let relies = scratch.relies();
        let uncopied = scratch.uncopied().to_vec();
        let fields = summarize.then(|| scratch.param_fields());
        SCRATCH.with(|s| *s.borrow_mut() = scratch);
        let path = || self.run.names().path(body.item);
        if let Err(what) = refused {
            return Err(NotImplemented::bug(
                Stage::Collect,
                format!("the ownership passes refused `{}`: {what}", path()),
            ));
        }
        if !uncopied.is_empty() {
            self.uncopied(&body, &uncopied)?;
        }
        if gates.runs(Step::VerifyOwned) {
            let errs = hd_tir::ir::verify_owned(&body, self);
            self.verified(&body, "the ownership passes' output", &errs)?;
        }
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        test_hooks::metadata::verify_fresh(&self.run.armed, self, &body);
        // Ownership decides every count; the proofs and selection after it
        // only remove or move them (#3148).
        if let Some(decided) = &decided {
            self.removes_only(&body, "the proofs and selection", decided)?;
        }
        // The exit set as statements, after the verifier
        // (`hd_tir::own::elaborate`).
        hd_tir::own::elaborate(&mut body, self)
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        Ok(Passed {
            body: self.lowered(body)?,
            summary,
            relies,
            fields,
        })
    }

    /// An elaborated body as a backend emits it and the store keeps it: its
    /// vectors legalized and its tail calls marked.
    fn lowered(&self, mut body: Body) -> StageResult<Body> {
        let gates = self.run.gates;
        let elaborated = (gates.runs(Step::Census)).then(|| hd_tir::own::census::Census::of(&body));
        // The Wasm table's vector legalization (`hd_layout::simd_legalize`):
        // a body with no vector pays one scan, a type test per `Prim`.
        let vectors = (0..body.len())
            .any(|i| hd_layout::simd_legalize::vector_at(&body, &self.run.pool, self, i));
        if gates.runs_on(Step::SimdLegalize, if vectors { fact::VECTORS } else { 0 }) {
            let known = &self.run.names().known;
            let target = hd_layout::simd_legalize::Target {
                pool: &self.run.pool,
                env: self,
                simd: known.simd,
                mask: known.mask,
            };
            hd_layout::simd_legalize::simd_legalize(&mut body, &target)?;
        }
        // The calls a release build may lower as tail calls, last: every
        // statement after a call is final (`hd_tir::own::tail`, #2422).
        if gates.runs(Step::TailCalls) {
            hd_tir::own::tail::mark(&mut body, self, gates.reads(Step::TailCalls, Release));
        }
        // The form a backend emits and the store keeps, held to the owned
        // verifier as the passes' output is, with the elaborated phase's
        // own contract, invariant 25: a lowering that breaks either fails
        // the cold build, not only a warm one that takes the body from the
        // store (#2860, #2861).
        if gates.runs(Step::VerifyElaborated) {
            let errs = hd_tir::ir::verify_owned(&body, self);
            self.verified(&body, "the elaborated form", &errs)?;
            lock(&self.run.counters).elaborated_verified += 1;
        }
        if let Some(elaborated) = &elaborated {
            self.removes_only(&body, "vector legalization and tail calls", elaborated)?;
        }
        Ok(body)
    }

    /// The build's internal error when `body` holds a count statement of
    /// some kind more often than `before` did: one the passes `what` names
    /// added after ownership decided the counts (#3148).
    fn removes_only(
        &self,
        body: &Body,
        what: &str,
        before: &hd_tir::own::census::Census,
    ) -> StageResult<()> {
        let added = before.added(&hd_tir::own::census::Census::of(body));
        if added.is_empty() {
            return Ok(());
        }
        Err(NotImplemented::bug(
            Stage::Collect,
            format!(
                "`{}`: {what} added count statements after ownership:\n{}",
                self.run.names().path(body.item),
                added.join("\n")
            ),
        ))
    }

    /// A verifier's first finding `errs` in `body`, the form `what`
    /// names, as the build's internal error.
    fn verified(
        &self,
        body: &Body,
        what: &str,
        errs: &[hd_tir::ir::VerifyError],
    ) -> StageResult<()> {
        match finding(&self.run.names().path(body.item), what, errs) {
            Some(text) => Err(NotImplemented::bug(Stage::Collect, text)),
            None => Ok(()),
        }
    }

    /// The copy verifier's findings in `body` (#1295): the build fails on
    /// the first with an internal error.
    fn uncopied(&self, body: &Body, sites: &[Uncopied]) -> StageResult<()> {
        let names = self.run.names();
        let path = names.path(body.item);
        let line = |s: &Uncopied| {
            let what = if s.retain {
                "Retain".to_owned()
            } else {
                s.capture.map_or_else(
                    || {
                        let place = body.decode_place(body.data[s.inst as usize][0]);
                        let place = place.map_or_default(|p| p.to_string());
                        format!("Read copy {place}")
                    },
                    |k| format!("capture copy ${}", body.cap_local[k as usize].raw()),
                )
            };
            let open = if s.copies == Tri::Maybe {
                " (a type parameter without a Copy bound)"
            } else {
                ""
            };
            format!(
                "`{path}` %{}: {what} : {}{open}",
                s.inst,
                hd_resolve::show_ty(&names, s.ty)
            )
        };
        Err(NotImplemented::bug(
            Stage::Collect,
            format!(
                "internal: copy of a non-copyable value in {} ({} findings)",
                line(&sites[0]),
                sites.len()
            ),
        ))
    }

    /// Roots `body`'s places again, across the calls that write nothing the
    /// body can reach (`hd_tir::ir::root_places`): the checker roots them
    /// across no call, so `self.items[self.pick()]` reads `self.items`
    /// before `pick` and the list's read must copy it (#1153). Only a body
    /// with such a call can fold more.
    fn root_across_pure_calls(&self, body: &mut Body) {
        let pure = |c: &Callee| !self.may_write(c);
        let any = (0..body.len())
            .any(|i| body.tags[i] == Tag::Call && body.callee(i).is_some_and(|c| pure(&c)));
        if any {
            Self::root(body, Some(&pure));
        }
    }

    /// Roots `body`'s places at their locals (`hd_tir::ir::root_places`).
    fn root(body: &mut Body, pure: Option<&dyn Fn(&Callee) -> bool>) {
        ROOTS.with(|r| {
            hd_tir::ir::root_places(body, pure, &mut r.borrow_mut());
        });
    }

    /// Generate a traversal and its handle family once per concrete target.
    /// Both specialization and collection reuse this query. The family index
    /// makes direct factory recovery independent of the eliminated call.
    pub(super) fn raw_supplied_family(
        &self,
        method: DefId,
        self_ty: Ty,
    ) -> StageResult<Option<std::sync::Arc<super::SuppliedFamily>>> {
        if let Some(cell) = lock(&self.p.supplied_families)
            .get(&(method, self_ty))
            .cloned()
            && let Some(result) = cell.get()
        {
            return result.clone();
        }
        let names = self.run.names();
        let cx = hd_structure::Cx {
            names: &names,
            items: self.p,
            stage: Stage::Collect,
        };
        if let Some(family) = self.stub_family(&cx, method, self_ty)? {
            return Ok(Some(family));
        }
        let Some(root) = hd_structure::supplied_root(&cx, method) else {
            return Ok(None);
        };
        let cell = lock(&self.p.supplied_families)
            .entry((root, self_ty))
            .or_default()
            .clone();
        if method != root {
            lock(&self.p.supplied_families)
                .entry((method, self_ty))
                .or_insert_with(|| cell.clone());
        }
        cell.get_or_init(|| {
            let Some(target) = hd_structure::dbg_target(&cx, self_ty) else {
                return Ok(None);
            };
            let Some(generated) = hd_structure::supplied(&cx, &target, root)? else {
                return Ok(None);
            };
            {
                let mut rets = lock(&self.p.supplied_rets);
                for item in &generated.helpers.items {
                    if let Some(sig) = item.sig() {
                        let ret = self.low(sig.ret);
                        if let Some(old) = rets.insert(item.def, ret) {
                            // ruled out: supplied factory signatures are templates
                            // over their explicit target and member arguments.
                            debug_assert_eq!(
                                old, ret,
                                "a supplied factory's return template is stable"
                            );
                        }
                    }
                }
            }
            // Hash the traversal once. Serializing the full target type in
            // every individual factory would multiply work for wide tuples.
            let bytes = hd_tir::wire::write_body(
                &generated.body,
                &self.run.pool,
                &self.run.paths,
                &self.run.syms,
            )?;
            let hash = hd_tir::wire::tir_hash(&bytes);
            let inlineable = hd_opt::inline::bounded_inline_metadata(&generated.body).is_some();
            let mut bodies = Vec::with_capacity(1 + generated.helpers.bodies.len());
            let mut index = HashMap::default();
            for body in std::iter::once(generated.body).chain(generated.helpers.bodies) {
                index.insert(body.item, bodies.len());
                bodies.push(body);
            }
            // Prove factories from their actual bodies, including user
            // metadata initializers. A generated name is never a purity fact.
            let factories_read_only =
                read_only_factories(&self.run.pool, self_ty, &bodies, &index, &|callee| {
                    self.intrinsic_may_write(callee)
                });
            Ok(Some(std::sync::Arc::new(super::SuppliedFamily {
                bodies,
                index,
                hash,
                inlineable,
                factories_read_only,
            })))
        })
        .clone()
    }

    /// A body collection generates (a supplied method's, a `dbg` body),
    /// after the ownership passes. Its places are rooted at their locals
    /// first, as the checker roots its bodies' (`hd_tir::ir::root_places`).
    pub(super) fn owned_generated(&self, mut body: Body) -> StageResult<Body> {
        // A generated body is built at its concrete type and gets no
        // `hd_mono::instantiate`, so a trait call it chose through a bound,
        // as a list literal's builder calls, is chosen at its closed
        // receiver here, as `fold_and_inline` chooses a plain body's.
        hd_tir::inline::rechoose(&mut body, &|t, s, a| OptEnv::select_choice(self, t, s, a));
        Self::root(&mut body, None);
        let body = self.own_passes(body, false)?.body;
        lock(&self.run.counters).uncached_owned += 1;
        Ok(body)
    }
}

/// The inliner's view of the program (`hd_opt::inline`): the driver's
/// tables and decoded bodies, and the backend's layout facts.
/// The Wasm backend's lowering cost of each row (`hd_wasm::cost`), over
/// this run's intrinsic keys and layouts: what the inliner prices a copy by.
impl Env<'_> {
    /// This backend's cost table for the program's layouts
    /// ([`hd_wasm::cost::Lowered`]), handed to `f`. The layouts are the
    /// run's, never a link's ([`hd_layout::cached_apart_for_run`]): a
    /// body owned on a thread that emits a link's units would otherwise
    /// put its answers in that link's cache, which the link's emission
    /// then reads, and a closure's type lays out apart in each (#2641).
    pub(super) fn with_lowered<R>(&self, f: impl FnOnce(&hd_wasm::cost::Lowered<'_>) -> R) -> R {
        let key = |def| ProgramEnv::intrinsic(self, def);
        let shape = |t: Ty| {
            if self.is_open(t) {
                return hd_wasm::cost::Shape::ONE;
            }
            hd_layout::cached_apart_for_run(self.run.layout_key, || {
                hd_layout::layout(&self.run.pool, self, t).map_or(hd_wasm::cost::Shape::ONE, |l| {
                    hd_wasm::cost::Shape {
                        scalars: l.scalars as usize,
                        in_memory: l.by_address(),
                    }
                })
            })
        };
        let closure_image = |t: Ty| {
            let pool = &self.run.pool;
            if self.is_open(t) || !matches!(pool.get(t), TyData::Closure { .. }) {
                return 0;
            }
            let repr = hd_mono::layout::strip_newtype(pool, self, t);
            if matches!(pool.get(repr), TyData::Adt(..)) {
                shape(repr).scalars.saturating_sub(1)
            } else {
                0
            }
        };
        f(&hd_wasm::cost::Lowered {
            intrinsic: &key,
            shape: &shape,
            closure_image: &closure_image,
        })
    }
}

impl hd_tir::inline::RowCost for Env<'_> {
    fn row(&self, body: &Body, i: usize, labelled: bool) -> usize {
        self.with_lowered(|l| hd_tir::inline::RowCost::row(l, body, i, labelled))
    }

    fn slot_access(&self, body: &Body, i: usize) -> usize {
        self.with_lowered(|l| hd_tir::inline::RowCost::slot_access(l, body, i))
    }

    fn lowers_to_call(&self, body: &Body, i: usize) -> bool {
        self.with_lowered(|l| hd_tir::inline::RowCost::lowers_to_call(l, body, i))
    }
}

impl OptEnv for Env<'_> {
    fn logical_variants(&self, ty: Ty) -> Option<usize> {
        match self.run.pool.get(ty) {
            TyData::Adt(AdtId::Sum, args) => Some(self.run.pool.list_items(args).len()),
            TyData::Adt(AdtId::Declared(def), _) => match &self.p.items.get(def.get()?)?.data {
                hd_resolve::ItemData::Enum { variants, .. } => Some(variants.len()),
                _ => None,
            },
            _ => None,
        }
    }

    fn inline_work(&self, work: hd_opt::inline::InlineWork) {
        let mut counters = lock(&self.run.counters);
        let total = &mut counters.inline_work;
        total.preparations += work.preparations;
        total.simplified += work.simplified;
        total.polls += work.polls;
        total.rows += work.rows;
        total.ancestor_queries += work.ancestor_queries;
        total.depth = total.depth.max(work.depth);
    }

    fn pool(&self) -> &hd_types::InternPool {
        &self.run.pool
    }

    fn prepare_copy(&self, body: &mut Body, hash: Hash128) -> Hash128 {
        let structure = hd_opt::structure_specialize::specialize_calls(self, body, hash);
        hd_opt::fact_specialize::specialize_calls(self, body, structure)
    }

    fn quiet(&self, body: &Body, i: usize) -> bool {
        match body.tags[i] {
            // A facts factory builds its static record once and only
            // returns it; a fact lookup only reads a list. A handle
            // factory evaluates its members' facts when it first builds,
            // so it is quiet only when those run nothing a program sees
            // (`inert_handle`, `annot.fact.eval.lazy`).
            hd_tir::Tag::Call => match body.callee(i) {
                Some(hd_tir::ir::Callee::Item { def, targs }) => self.quiet_item(def, targs),
                _ => false,
            },
            hd_tir::Tag::Drop => body
                .local_in_place(body.data[i][0])
                .is_some_and(|l| !self.holds_drop_value(body.local_ty[l.idx()])),
            _ => false,
        }
    }

    fn lifted_args(
        &self,
        def: DefId,
        args: TyList,
        [sub, first, own, context]: [u32; 4],
    ) -> Option<TyList> {
        let (generic, _) = OptEnv::checked_body(self, def)?;
        let around = self.lifting(def, generic).scope(sub as usize);
        let own = self.run.pool.list_items(TyList(own));
        hd_mono::lifted_args(
            &self.run.pool,
            self,
            def,
            args,
            &around,
            (first, own, TyList(context)),
        )
    }

    fn lifted_body(&self, def: DefId, at: TyList) -> Option<(Body, Hash128)> {
        let (generic, hash) = OptEnv::checked_body(self, def)?;
        let template = self.lifted_template(def, at, generic)?;
        // The function, not the sub-bodies of its parameters' defaults.
        let sub = (self.lifted_subs(def, at).into_iter()).find(|&k| generic.sub_is_generic(k))?;
        let choose = |t, s, a| OptEnv::select_choice(self, t, s, a);
        // One build per lifted instance: the inliner asks once per callee
        // key (`hd_opt::inline::Memo`), as collection builds an instance.
        lock(&self.run.counters).instances_built += 1;
        let body = hd_mono::instantiate(
            &self.run.pool,
            self,
            def,
            at,
            Cow::Borrowed(&*template),
            &choose,
        );
        let budget = hd_opt::inline::COPY_METADATA_BUDGET;
        Some((hd_tir::inline::function_body(&body, sub, budget)?, *hash))
    }

    fn once_body(&self, def: DefId, args: TyList) -> Option<(std::sync::Arc<Body>, Hash128)> {
        // A tuple's or union's handle is a member of its supplied family,
        // built at its closed target; another target's is its own
        // generated body, instantiated.
        if let Some((family, at)) = self.supplied_member((def, args)) {
            let body = family.bodies.get(at)?;
            return (body.kind == hd_tir::BodyKind::Handle)
                .then(|| (std::sync::Arc::new(body.clone()), family.hash));
        }
        let (checked, hash) = OptEnv::checked_body(self, def)?;
        if checked.kind != hd_tir::BodyKind::Handle {
            return None;
        }
        let choose = |t, s, a| OptEnv::select_choice(self, t, s, a);
        let body = hd_mono::instantiate(
            &self.run.pool,
            self,
            def,
            args,
            Cow::Borrowed(checked),
            &choose,
        );
        Some((std::sync::Arc::new(body), *hash))
    }

    fn constant_global(&self, def: DefId) -> Option<hd_opt::static_data::Constant> {
        let (init, value) = self.stored_constant(def)?;
        let (body, hash, _) = self.init_source(init)?;
        Some(hd_opt::static_data::Constant {
            body: body.clone(),
            hash: *hash,
            value,
        })
    }

    fn closure_shares(&self, closure: Ty) -> bool {
        let TyData::Closure { item, sub, .. } = self.run.pool.get(closure) else {
            return false;
        };
        let Some((checked, _)) = OptEnv::checked_body(self, item) else {
            return false;
        };
        (0..checked.len())
            .find(|&i| {
                checked.tags[i] == hd_tir::Tag::Closure
                    && checked.data[i][0] == sub
                    && !checked.is_instantiation(i)
            })
            .is_some_and(|made| {
                let record = checked.record(checked.data[made][1]);
                let (start, count) = (record[0] as usize, record[1] as usize);
                checked.cap_mode[start..start + count]
                    .iter()
                    .any(|m| m.shares())
            })
    }

    fn closure_body(&self, closure: Ty) -> Option<(Body, Hash128, Vec<bool>)> {
        let TyData::Closure {
            item,
            sub,
            args,
            captures,
            ..
        } = self.run.pool.get(closure)
        else {
            return None;
        };
        if args != TyList::EMPTY {
            return None;
        }
        let (checked, hash) = OptEnv::checked_body(self, item)?;
        // The literal that makes the closure: its captures, by value and
        // in the order of the type's, are the copy's first locals.
        let made = (0..checked.len()).find(|&i| {
            checked.tags[i] == hd_tir::Tag::Closure
                && checked.data[i][0] == sub
                && !checked.is_instantiation(i)
        })?;
        let record = checked.record(checked.data[made][1]);
        let (start, count) = (*record.first()? as usize, *record.get(1)? as usize);
        let modes = checked.cap_mode.get(start..start + count)?;
        if count != self.run.pool.list_items(captures).len() {
            return None;
        }
        let shared = modes.iter().map(|m| m.shares()).collect();
        let choose = |t, s, a| OptEnv::select_choice(self, t, s, a);
        let body = hd_mono::instantiate(
            &self.run.pool,
            self,
            item,
            TyList::EMPTY,
            Cow::Borrowed(checked),
            &choose,
        );
        let budget = hd_opt::inline::COPY_METADATA_BUDGET;
        let copy = hd_tir::inline::function_body(&body, sub as usize, budget)?;
        // A generic local function inside would need the item's instance
        // arguments, which the copy's caller does not have.
        if (0..copy.len()).any(|i| copy.tags[i] == hd_tir::Tag::Closure && copy.is_instantiation(i))
        {
            return None;
        }
        let mut h = StableHasher::new("closure-code");
        h.hash(*hash);
        h.u32(sub);
        Some((copy, h.finish(), shared))
    }

    fn call_may_write(&self, callee: &Callee) -> bool {
        if self.call_reads(callee).is_some() {
            return false;
        }
        if !self.run.summarizes() {
            return self.declared_may_write(callee);
        }
        // Never the walk's `memory` table, which a body's entry may come
        // before (#3037): the resolved effects, a function of the program.
        let node = self.callee_node(callee);
        if node.is_some_and(|node| ProgramEnv::suspends(self, node.0)) {
            return true;
        }
        if let Some(node) = node
            && self.intrinsic(node.0).is_none()
            && let Some((writes, _)) = self.resolved_effects(node)
        {
            return writes.any();
        }
        self.declared_writes(callee).any()
    }

    fn simplify(&self, copy: &mut Body, inlined: bool, hash: Hash128) -> Option<Hash128> {
        // No `decided`: only a derived copy takes the structure and facts
        // folds (`OptEnv::prepare_copy`), and only in a pipeline with
        // `const_fold`, whose fold runs whether or not they decided.
        self.clean(copy, Cleanup::Copy { inlined }, hash).ok()
    }

    fn clean_copy(&self, copy: &mut Body) {
        // A copy the pass refuses stays as it was: it is only priced.
        if self.run.gates.runs(Step::SiteSroa) {
            let copies = |t| hd_tir::own::OwnCx::copies(self, t) == hd_tir::own::Tri::Yes;
            let spill = hd_opt::sroa::ColdSpill::Off;
            let _ = pass(
                || Some(self.tables()),
                "sroa",
                copy,
                |copy, rec| {
                    rec.given("spill", spill);
                    hd_opt::sroa::run(
                        copy,
                        &self.run.pool,
                        &|t| rec.ask("copies", t, || copies(t)),
                        spill,
                        &|def| rec.ask("intrinsic", def, || false),
                    )
                },
            );
        }
    }

    fn thread_copy(&self, copy: &mut Body) -> Option<()> {
        if self.run.gates.runs(Step::SiteKnownCtor) {
            let copies = |t| hd_tir::own::OwnCx::copies(self, t) == hd_tir::own::Tri::Yes;
            let payload = self.run.syms.intern("$payload");
            let mapped = pass(
                || Some(self.tables()),
                "map_returns",
                copy,
                |copy, rec| {
                    let plain = |t| !OwnCx::counted(self, t) && self.holds_drop(t) == Tri::No;
                    hd_opt::known_ctor::map_returns(
                        copy,
                        &|t| rec.ask("copies", t, || copies(t)),
                        &|t| rec.ask("plain", t, || plain(t)),
                        self.run.pool.target(),
                    )
                },
            );
            let threaded = pass(
                || Some(self.tables()),
                "known_ctor",
                copy,
                |copy, rec| {
                    rec.given("temp", payload);
                    let copies = |t| rec.ask("copies", t, || copies(t));
                    hd_opt::known_ctor::run(copy, &copies, payload)
                },
            )
            .ok()?
                || mapped;
            if self
                .run
                .gates
                .runs_on(Step::SiteFold, if threaded { fact::THREADED } else { 0 })
            {
                // The site's first fold precedes threading. Normalize the
                // newly exposed landings once before pricing what will splice.
                if let Some(folded) =
                    hd_mono::defaults::fold(copy, &|_| None, true, self.run.pool.target())
                {
                    *copy = folded;
                }
                self.discard_dead(copy);
            }
            pass(
                || Some(self.tables()),
                "control",
                copy,
                |copy, _| hd_opt::control::run(copy, self.run.pool.target()),
            )
            .ok()?;
        }
        Some(())
    }

    fn retained_call_cost(&self, callee: &Callee) -> usize {
        let def = match *callee {
            Callee::Item { def, .. } => def,
            Callee::TraitMethod {
                trait_,
                method,
                self_ty,
                choice: (ChoiceKind::Impl, owner),
                ..
            } => {
                if hd_mono::dispatches_through_table(&self.run.pool, self, self_ty, trait_) {
                    return 0;
                }
                let Some(item) = self.p.items.get(method) else {
                    return 0;
                };
                let names = self.run.names();
                // Use the existing member-path index, not impl_target's
                // method scan and generic-argument unification. A missing
                // member uses the trait's default declaration.
                names
                    .paths
                    .find(
                        hd_base::PathId::from_raw(owner),
                        hd_intern::PathKind::Member,
                        names.text(item.name),
                    )
                    .map(|path| DefId::from_raw(path.raw()))
                    .filter(|&def| self.p.items.get(def).is_some())
                    .unwrap_or(method)
            }
            Callee::TraitMethod { .. } => return 0,
        };
        // A retained runtime/cold boundary dominates a small automatic
        // copy's budget. Explicit Always still overrides this price.
        if self.inline_hint(def) == InlineHint::Never
            || self
                .intrinsic(def)
                .is_some_and(|key| hd_wasm::intrinsic_boundary(&key).is_some())
        {
            hd_opt::inline::LOCALLY_HOT_THRESHOLD
        } else {
            0
        }
    }

    fn memo(&self) -> Option<&hd_opt::inline::Memo> {
        self.run.summaries.as_ref().map(|all| &all.inline)
    }

    fn reads_open(&self) {
        reuse::open_frame();
    }

    fn reads_close(&self) -> hd_opt::inline::CopyReads {
        self.run.close_frame(self.p).map(Into::into)
    }

    fn reads_note(&self, reads: &hd_opt::inline::CopyReads) {
        reuse::absorb(reads.as_deref());
    }

    fn reads_bodies(&self, defs: &[DefId]) {
        note_reads(defs);
    }

    fn memory_value(&self, t: Ty) -> (bool, bool) {
        if self.is_open(t) {
            return (false, false);
        }
        hd_layout::cached_apart_for_run(self.run.layout_key, || {
            hd_layout::layout(&self.run.pool, self, t)
                .map_or_default(|l| (l.by_address(), l.contains_memory))
        })
    }

    fn const_fold(&self) -> bool {
        self.run.gates.reads(Step::Inline, Flag(flags::CONST_FOLD))
    }

    fn derived_method(&self, def: DefId) -> bool {
        use hd_resolve::ImplKind;
        let items = &self.p.items;
        let Some(hd_resolve::ItemData::Method { owner, .. }) = items.get(def).map(|i| &i.data)
        else {
            return false;
        };
        matches!(
            items.get(*owner).map(|i| &i.data),
            Some(hd_resolve::ItemData::Impl { kind, .. }) if matches!(
                kind,
                ImplKind::Template
                    | ImplKind::TupleTemplate
                    | ImplKind::UnionTemplate
                    | ImplKind::Derivation
                    | ImplKind::Derived
            )
        )
    }

    fn local_readers(&self) -> bool {
        self.run
            .gates
            .reads(Step::Inline, Flag(flags::LOCAL_READERS))
    }

    fn fresh_allocator(&self, def: DefId) -> bool {
        self.p
            .items
            .get(def)
            .is_some_and(|i| i.alloc() == AllocKind::Fresh)
    }

    fn frees(&self, def: DefId) -> bool {
        self.p
            .items
            .get(def)
            .is_some_and(|i| i.alloc() == AllocKind::Free)
    }

    fn cold_item(&self, def: DefId) -> bool {
        self.p
            .items
            .get(def)
            .is_some_and(|i| i.inline() == hd_resolve::iface::COLD)
    }

    fn inline_hint(&self, def: DefId) -> InlineHint {
        // A scenario-held body is replaced by a pending poll at emission.
        // Its written body cannot prove readiness or replace that boundary.
        if self
            .run
            .scenario_hold_target()
            .is_some_and(|(held, _)| held == def)
        {
            return InlineHint::Never;
        }
        self.p
            .items
            .get(def)
            .map_or(InlineHint::Default, |i| match i.inline() {
                hd_resolve::iface::INLINE_AUTO => InlineHint::Auto,
                hd_resolve::iface::INLINE_ALWAYS => InlineHint::Always,
                hd_resolve::iface::INLINE_NEVER | hd_resolve::iface::COLD => InlineHint::Never,
                _ => InlineHint::Default,
            })
    }

    fn signature(&self, def: DefId) -> Option<(Vec<Ty>, bool, bool)> {
        if let Some(sig) = self.sig(def) {
            return Some((
                sig.params.iter().map(|&(_, t)| t).collect(),
                sig.suspends,
                sig.row != hd_types::RowId::EMPTY,
            ));
        }
        // Defaults have checked parameter locals, but no item signature.
        // Read their declaration without starting ownership recursively.
        let (body, _) = self.checked_body(def)?;
        (body.kind == hd_tir::BodyKind::Default).then(|| {
            let params = hd_tir::own::params(body)
                .iter()
                .map(|&l| body.local_ty[l as usize])
                .collect();
            (params, false, false)
        })
    }

    fn result(&self, def: DefId) -> Option<Ty> {
        if let Some(sig) = self.sig(def) {
            return Some(sig.ret);
        }
        let (body, _) = self.checked_body(def)?;
        (body.kind == hd_tir::BodyKind::Default)
            .then(|| body.sub_root.first().map(|&root| body.ty[root as usize]))
            .flatten()
    }

    fn checked_body(&self, def: DefId) -> Option<&(Body, Hash128)> {
        self.run.decode(self.run.lazy_body(self.p, def)?)
    }

    fn fresh_body(&self, def: DefId) -> Option<Body> {
        let run = self.run;
        let (m, entry, at) = run.lazy_body(self.p, def)?.wire.as_ref()?;
        let mut fresh =
            hd_tir::wire::read_body(entry.get(at.clone())?, &run.pool, &run.paths, &run.syms)?;
        run.checked_room_calls(&mut fresh, Hash128::default());
        run.simd_reference_calls(&mut fresh, Hash128::default(), Some(&self.p.items));
        // A fetched package's call-site records keep the cleared
        // root-package bit `decode` gave them (`fn.caller.root-package`), so
        // its `dbg` calls print nothing (`module.dbg.dependency`).
        if run.fetched[usize::from(run.table.modules[*m].package)] {
            crate::dbg::foreign_sites(&mut fresh, |d| {
                self.p
                    .items
                    .get(d)
                    .and_then(hd_resolve::Item::fn_attrs)
                    .is_some_and(hd_resolve::FnAttrs::takes_site)
            });
        }
        Some(fresh)
    }

    fn reference(&self, t: Ty) -> bool {
        self.layout_facts(t).1.is_some()
    }

    fn counted_value(&self, t: Ty) -> bool {
        OwnCx::counted(self, t)
    }

    fn lent_referent(&self, t: Ty) -> Option<Ty> {
        // A layout that fits in locals is not necessarily Copy. A promoted
        // argument reads that value out of the caller's place, and another
        // use of the place can make the ownership passes keep that read as
        // a copy. Keep such a reader's reference instead.
        hd_layout::facts::lent_referent(&self.run.pool, self, t)
            .filter(|&referent| self.copies(referent) == Tri::Yes)
    }

    /// A value no copy may take: one that holds a `std.rt.Drop`, or a type
    /// that is not `Copy`, whose by-value binding the passes could only
    /// keep by borrowing, which a later copy in the same body may refuse.
    fn rooted_referent(&self, t: Ty) -> Option<Ty> {
        hd_layout::facts::rooted_referent(&self.run.pool, self, t).or_else(|| {
            hd_layout::facts::lent_referent(&self.run.pool, self, t)
                .filter(|&r| self.copies(r) == Tri::No)
        })
    }

    fn counted_referent(&self, t: Ty) -> bool {
        hd_layout::facts::lent_referent(&self.run.pool, self, t).is_some()
            && hd_layout::facts::promotable_referent(&self.run.pool, self, t).is_none()
    }

    /// The item and type arguments a trait call chosen as an impl runs:
    /// the impl's method at the impl's arguments, bound from the receiver
    /// and the trait's arguments as selection binds them (`Bind` steps
    /// included), then the method's own; or the trait's default body at the
    /// receiver and the call's.
    fn impl_target(&self, callee: &Callee) -> Option<(DefId, TyList)> {
        let &Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            targs,
            choice: (ChoiceKind::Impl, d),
        } = callee
        else {
            return None;
        };
        Targets::lookup(callee, || {
            let (pool, impl_) = (&self.run.pool, DefId::from_raw(d));
            // A trait value receiver dispatches through its table, and a
            // derived newtype impl forwards to its base's, whatever the choice.
            if hd_mono::dispatches_through_table(pool, self, self_ty, trait_)
                || self.intrinsic(method).is_some()
                || self.is_derived_newtype_impl(impl_)
            {
                return None;
            }
            let items = pool.list_items(targs);
            let Some(m) = self.impl_method(impl_, method) else {
                return Some((method, pool.list(&[&[self_ty], items].concat())));
            };
            let (trait_args, own) = items.split_at(self.trait_arity(trait_).min(items.len()));
            let at = self.impl_row(impl_)?;
            let table = self.impls.table(at.module)?;
            let types = pool.types();
            let row = at.row as usize;
            let mut all =
                hd_types::solver::impl_args(types, self.impls, table, row, self_ty, trait_args)?;
            all.extend_from_slice(own);
            Some((m, pool.list(&all)))
        })
    }

    /// The impl of `trait_` at a concrete receiver and trait arguments, as
    /// collection selects it; `None` for an open type or a compiler-supplied
    /// implementation.
    fn select_impl(&self, trait_: DefId, self_ty: Ty, targs: TyList) -> Option<DefId> {
        match self.solve(trait_, self_ty, targs)? {
            Chosen::Impl(d) => Some(d),
            Chosen::Builtin(_) => None,
        }
    }

    /// As `hd_mono`'s collection chooses a bound's call (`Cx::scan`): a
    /// trait value dispatches through its table, whatever was chosen, so
    /// it is left to that; a private template's trait (`DbgStructural`,
    /// `WireStructural`), which no impl answers, is the compiler's template
    /// at every receiver (`ProgramEnv::private_templates`; collection reads
    /// no choice for it);
    /// any other closed receiver runs the impl or builtin the solver
    /// selects.
    fn select_choice(&self, trait_: DefId, self_ty: Ty, targs: TyList) -> Option<Chosen> {
        if hd_mono::dispatches_through_table(&self.run.pool, self, self_ty, trait_) {
            return None;
        }
        // Clone's template supplies only the structural fallback. A
        // concrete bound may select a written impl or a bitwise copy.
        if trait_ != self.run.known.clone
            && ProgramEnv::private_templates(self)
                .0
                .iter()
                .any(|&(.., template)| template == trait_)
        {
            return Some(Chosen::Builtin(0));
        }
        self.solve(trait_, self_ty, targs)
    }

    fn sole_caller(&self, def: DefId) -> Option<DefId> {
        self.noted_sole_caller(def)
    }

    fn supplied_traversal(
        &self,
        origin: DefId,
        callee: &Callee,
    ) -> Option<(
        Body,
        Hash128,
        TyList,
        hd_opt::structure_specialize::Traversal,
    )> {
        use hd_opt::structure_specialize::Traversal;
        let Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            targs,
            ..
        } = *callee
        else {
            return None;
        };
        if trait_ != self.run.known.structure || self.is_open(self_ty) {
            return None;
        }
        let kind = match self
            .run
            .names()
            .paths
            .segment(hd_base::PathId::from_raw(method.raw()))
        {
            "walk" => Traversal::Walk,
            "build" => Traversal::Build,
            "describe" => Traversal::Describe,
            _ => return None,
        };
        // As in collection, private templates select the supplied
        // traversal of the declaration regardless of public evidence.
        let (templates, _) = ProgramEnv::private_templates(self);
        let (def, args) = if templates.iter().any(|&(own, ..)| own == origin) {
            let pool = &self.run.pool;
            self.node(
                method,
                pool.list(&[&[self_ty], pool.list_items(targs)].concat()),
            )
        } else {
            self.supplied_builtin_node(callee)?
        };
        let (family, index) = self.supplied_member((def, args))?;
        // A counted build can drop the directory and next call. Cap
        // speculative work by rows and operands before cloning, then
        // require the full metadata budget on the actual replacement.
        let template = &family.bodies[index];
        if !(family.inlineable
            || kind == Traversal::Build
                && template.len().saturating_add(template.extra.len())
                    <= hd_opt::inline::COPY_METADATA_BUDGET)
        {
            return None;
        }
        Some((family.bodies[index].clone(), family.hash, args, kind))
    }

    fn directory_method(&self, def: DefId, name: &str, receiver: Ty) -> bool {
        let Some(item) = self.p.items.get(def) else {
            return false;
        };
        let names = self.run.names();
        let hd_resolve::ItemData::Method { owner, .. } = item.data else {
            return false;
        };
        let Some(hd_resolve::ItemData::Impl {
            trait_, self_ty, ..
        }) = self.p.items.get(owner).map(|i| &i.data)
        else {
            return false;
        };
        // The source signature fixes the directory type. The proof
        // follows the original parameter and its infos projection.
        let TyData::Ref { inner, .. } = names.pool.get(receiver) else {
            return false;
        };
        let Some((expected, _)) = names.pool.adt(inner) else {
            return false;
        };
        *trait_ == DefId::NONE
            && names.text(item.name) == name
            && names.pool.sole_arg(*self_ty, expected).is_some()
    }
    fn index_method(&self) -> DefId {
        self.run.known.index_method
    }
    fn inert_variant(&self, body: &Body, i: usize) -> bool {
        let ty = body.ty[i];
        // The constructor fixes the active case. Fields of other cases
        // cannot own anything here. A user destructor still sees the tag.
        !self.is_open(ty)
            && self.counted(ty)
            && self.own_drop(ty) == Tri::No
            && body.record(body.data[i][1]).iter().all(|&v| {
                body.value_ty(v)
                    .is_some_and(|field| !self.counted(field) && self.holds_drop(field) == Tri::No)
            })
    }

    fn private_template(&self, callee: &Callee) -> Option<Node> {
        let Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            targs,
            choice: (ChoiceKind::Builtin, _),
        } = *callee
        else {
            return None;
        };
        let &(def, ..) = ProgramEnv::private_templates(self)
            .0
            .iter()
            .find(|&&(_, m, t)| m == method && t == trait_)?;
        if self.is_open(self_ty)
            || hd_layout::strip_newtype(&self.run.pool, self, self_ty) != self_ty
        {
            return None;
        }
        // Match collection's private-template selection. In particular a
        // copy shim or an explicit implementation is never a template.
        if OwnCx::copies(self, self_ty) != Tri::No
            || !matches!(
                self.select_choice(trait_, self_ty, targs)?,
                Chosen::Builtin(_)
            )
        {
            return None;
        }
        Some((def, self.run.pool.list(&[self_ty])))
    }
    fn source_method(&self, method: DefId, name: &str) -> bool {
        self.run
            .names()
            .paths
            .segment(hd_base::PathId::from_raw(method.raw()))
            == name
    }
    fn list_iteration(&self) -> (DefId, DefId) {
        let items = &self.run.known.boundary;
        (items.into_iter, items.next)
    }
    fn counted_build(
        &self,
        method: DefId,
        args: TyList,
        cursor: u32,
        sequential: bool,
        subject: Option<u32>,
    ) -> Option<Body> {
        let names = self.run.names();
        let cx = hd_structure::Cx {
            names: &names,
            items: self.p,
            stage: Stage::Collect,
        };
        let target = hd_structure::dbg_target(&cx, *names.pool.list_items(args).first()?)?;
        hd_structure::counted_build(&cx, &target, method, cursor, sequential, subject).ok()?
    }

    fn generated_structure_walk(&self, def: DefId) -> bool {
        hd_structure::is_generated_walk(&self.run.names(), def)
    }

    fn generated_structure_build(&self, def: DefId) -> bool {
        hd_structure::generated_body(&self.run.names(), def)
            == Some(hd_structure::GeneratedBody::Build)
    }

    fn generated_structure_describe(&self, def: DefId) -> bool {
        hd_structure::generated_body(&self.run.names(), def)
            == Some(hd_structure::GeneratedBody::Describe)
    }

    fn describer_trait(&self) -> DefId {
        self.run.known.describer
    }

    fn walker_trait(&self) -> DefId {
        self.run.known.walker
    }

    fn source_trait(&self) -> DefId {
        self.run.known.source
    }

    fn walker_data_variant(&self) -> DefId {
        self.run.known.walker_data_variant
    }

    fn walker_data_member(&self) -> DefId {
        self.run.known.walker_data_member
    }

    fn generated_structure_handle(&self, def: DefId) -> Option<GeneratedHandle> {
        match hd_structure::generated_body(&self.run.names(), def)? {
            hd_structure::GeneratedBody::Handle(hd_structure::GeneratedHandle::Variant {
                variant,
            }) => Some(GeneratedHandle::Variant { variant }),
            hd_structure::GeneratedBody::Handle(hd_structure::GeneratedHandle::Field {
                variant,
                field,
                ..
            }) => Some(GeneratedHandle::Field { variant, field }),
            _ => None,
        }
    }

    fn inert_handle(&self, def: DefId, args: TyList) -> Option<(bool, Hash128)> {
        self.generated_structure_handle(def)?;
        // A tuple's factory is a member of its supplied family; another
        // target's is its own generated body.
        let supplied = self.supplied_member((def, args));
        let (b, hash) = match &supplied {
            Some((family, at)) => (family.bodies.get(*at)?, family.hash),
            None => self.checked_body(def).map(|(b, h)| (b, *h))?,
        };
        // The root builds the record; its closures (`get`, `default`) run
        // only when called.
        let topo = hd_tir::ir::Topology::new(b);
        let instance = self.node(def, args);
        let runs = (0..b.len()).any(|i| {
            topo.sub[i] == 0
                && !(b.tags[i] == Tag::Call && self.discardable_call(instance, b, i))
                && !(b.tags[i] == Tag::DefaultCall && self.inert_fact_list(b, i))
                && matches!(
                    b.tags[i],
                    Tag::Call
                        | Tag::CallValue
                        | Tag::DefaultCall
                        | Tag::Intrinsic
                        | Tag::Await
                        | Tag::AwaitValue
                        | Tag::AwaitAll
                )
        });
        // The answer now depends on summaries below the factory. Changing
        // a helper from an allocator to an observable call invalidates reuse.
        let mut key = hd_base::StableHasher::new("handle-effects-v3");
        key.hash(hash);
        key.u8(u8::from(runs));
        Some((!runs, key.finish()))
    }

    fn reads_fact(&self, def: DefId) -> bool {
        def == self.run.known.fact_find
    }

    /// `List.is_empty`, by what it is rather than by its impl's header
    /// text, which a bound edit changes: the method `is_empty` of an
    /// inherent implementation for `List`. Cost: two item lookups and a
    /// scan of that implementation's method rows.
    fn list_is_empty(&self, def: DefId) -> bool {
        let item = |d: DefId| self.p.items.get(d).map(|i| &i.data);
        let Some(hd_resolve::ItemData::Method { owner, .. }) = item(def) else {
            return false;
        };
        let Some(hd_resolve::ItemData::Impl {
            trait_,
            self_ty,
            methods,
            ..
        }) = item(*owner)
        else {
            return false;
        };
        let names = self.run.names();
        *trait_ == DefId::NONE
            && self
                .run
                .pool
                .sole_arg(*self_ty, self.run.known.list)
                .is_some()
            && methods
                .iter()
                .any(|&(name, m)| m == def && names.text(name) == "is_empty")
    }

    fn strip(&self, t: Ty) -> Ty {
        hd_layout::strip_newtype(&self.run.pool, self, t)
    }
    fn mutable_counted_ref_target(&self, t: Ty) -> Option<Ty> {
        let TyData::Ref {
            inner,
            mutable: true,
            ..
        } = self.run.pool.get(t)
        else {
            return None;
        };
        Some(hd_layout::strip_newtype(
            &self.run.pool,
            self,
            self.low(inner),
        ))
    }
}

impl Env<'_> {
    /// The init body of the module of top-level binding `def`, and the
    /// value its one store gives ([`OptEnv::constant_global`]).
    pub(super) fn stored_constant(&self, def: DefId) -> Option<(DefId, u32)> {
        let run = self.run;
        let m = run.item_module(def)?.idx();
        let names = run.names();
        let path = &run.table.modules[m].path;
        let init = hd_check::default_body_def(&names, names.item(path, "init"), "init");
        // Its value depends on the init body, which each asker records,
        // whatever the answer, as it does whether the binding is constant.
        if !self.module_constants(m, init)?.contains(&def) {
            return None;
        }
        note_reads(&[init]);
        let (.., stored) = self.init_source(init)?;
        Some((init, *stored.get(&def)?))
    }

    /// Module init `init` at its instance, with its hash and the bindings
    /// it stores once, made once per run.
    pub(super) fn init_source(&self, init: DefId) -> Option<&super::InitSource> {
        let run = self.run;
        let m = run.item_module(init)?.idx();
        let made = run.init_sources[m].get_or_init(|| {
            let (checked, hash) = OptEnv::checked_body(self, init)?;
            let choose = |t, s, a| OptEnv::select_choice(self, t, s, a);
            let body = hd_mono::instantiate(
                &run.pool,
                self,
                init,
                TyList::EMPTY,
                Cow::Borrowed(checked),
                &choose,
            );
            let stored = hd_opt::static_data::stored_globals(&body);
            Some((std::sync::Arc::new(body), *hash, stored))
        });
        made.as_ref()
    }

    /// Whether a call of `def` at `args` has no effect a caller sees: a
    /// generated body that builds a record once, or a fact lookup.
    pub(super) fn quiet_item(&self, def: DefId, args: TyList) -> bool {
        self.run.known.is_fact_lookup(def)
            || match hd_structure::generated_body(&self.run.names(), def) {
                Some(hd_structure::GeneratedBody::Facts) => true,
                Some(hd_structure::GeneratedBody::Handle(_)) => {
                    matches!(self.inert_handle(def, args), Some((true, _)))
                }
                _ => false,
            }
    }

    /// The parameters `node` takes with no count by its declaration alone:
    /// [`Env::lent_mask`] without the summary, which `node`'s own component
    /// does not have while it is built. An answer the stage keeps must not
    /// depend on when it was asked.
    pub(super) fn declared_lends(&self, node: Node) -> u64 {
        let returned = self
            .return_loan_layout(node.0, node.1)
            .map_or(0, |p| 1u64 << p);
        returned | self.default_borrows(node)
    }
}

impl Env<'_> {
    /// What the solver selects for `trait_` at a closed receiver and trait
    /// arguments: an impl item, or a compiler-supplied implementation by
    /// the checker's word for it (`hd_check` `choice_of`); `None` for an
    /// open type or no selection.
    fn solve(&self, trait_: DefId, self_ty: Ty, targs: TyList) -> Option<Chosen> {
        let types = self.run.pool.types();
        let items = types.list_items(targs);
        let args = &items[..self.trait_arity(trait_).min(items.len())];
        if std::iter::once(&self_ty)
            .chain(args)
            .any(|&t| self.is_open(t))
        {
            return None;
        }
        let tref = TraitRef {
            trait_,
            self_ty,
            args: types.list(args),
        };
        let (universe, global) = self.solving();
        let mut cx = SolveCx {
            pool: types,
            env: &ParamEnv::default(),
            universe,
            impls: self.impls,
            decls: self,
            body_memo: &mut BodyMemo::default(),
            global,
        };
        match TableSolver.select(&mut cx, ConcreteTraitRef(tref)).ok()? {
            Selection::Impl { impl_row, .. } => Some(Chosen::Impl(
                self.impls.table(impl_row.module)?.def[impl_row.row as usize],
            )),
            Selection::Builtin(b) => Some(Chosen::Builtin(1 + b as u32)),
        }
    }
}

impl Env<'_> {
    /// cost: one scan of the fact instructions and operands per distinct
    /// handle factory in this walk, and one cached effect summary per fact
    /// function it calls (`discardable_call`); no body is walked again.
    /// A declaration factory that only boxes literal Copy records, or the
    /// results of fact functions with no effect, and builds their list has
    /// no initializer whose effect a program sees: `rename("id")` is such a
    /// fact, and a function that counts its calls is not (#3337). Check
    /// every row, including other facts on the same handle and unused
    /// expressions.
    fn inert_fact_list(&self, handle: &Body, call: usize) -> bool {
        use hd_mono::facts::SourceEnv;
        use hd_tir::ir::{Coercion, Ref};
        let record = handle.record(handle.data[call][0]);
        let Some(&raw) = record.first() else {
            return false;
        };
        let def = DefId::from_raw(raw);
        let node = self.node(def, TyList(record.get(1).copied().unwrap_or(0)));
        let Some((b, _)) = self.checked_body(def) else {
            return false;
        };
        if b.kind != hd_tir::BodyKind::Fact {
            return false;
        }
        let Some(items) = self.fact_items_type() else {
            return false;
        };
        let Some(facts) = self.fact_value_type() else {
            return false;
        };
        let Some(builder) = self.fact_builder() else {
            return false;
        };
        let mut capacity = None;
        let mut pushes = 0;
        for (i, tag) in b.tags.iter().enumerate() {
            let [a, data] = b.data[i];
            let safe = match tag {
                Tag::NewStruct => {
                    b.ty[i] == facts
                        || (hd_tir::own::OwnCx::copies(self, b.ty[i]) == hd_tir::own::Tri::Yes
                            && b.record(data).iter().all(|v| v & Ref::CONST_BIT != 0))
                }
                Tag::Store => matches!(b.stored_local(i), Some((_, true))),
                Tag::Ref | Tag::Read => b.local_in_place(a).is_some(),
                Tag::Coerce => b.record(data).first() == Some(&(Coercion::RefToTraitValue as u32)),
                Tag::Block | Tag::RefDyn => true,
                Tag::Call => match b.callee(i) {
                    Some(Callee::TraitMethod {
                        method, self_ty, ..
                    }) if self_ty == items && method == builder.start && capacity.is_none() => {
                        let &[v] = b.call_args(i) else {
                            return false;
                        };
                        if v & Ref::CONST_BIT == 0 {
                            return false;
                        }
                        capacity = b.consts.get((v & !Ref::CONST_BIT) as usize).map(|c| c.1);
                        capacity.is_some()
                    }
                    Some(Callee::TraitMethod {
                        method, self_ty, ..
                    }) if self_ty == items && method == builder.push && capacity.is_some() => {
                        pushes += 1;
                        true
                    }
                    Some(Callee::Item { .. }) => self.discardable_call(node, b, i),
                    _ => false,
                },
                _ => false,
            };
            if !safe {
                return false;
            }
        }
        capacity == Some(pushes)
    }
}

impl hd_mono::facts::SourceEnv for Env<'_> {
    fn fact_pool(&self) -> &InternPool {
        &self.run.pool
    }
    fn fact_handle_type(&self, ty: Ty) -> bool {
        let pool = &self.run.pool;
        let known = &self.run.known;
        let record = |t: Ty| {
            matches!(pool.get(t), TyData::Adt(AdtId::Declared(d), _)
                if d == known.field || d == known.variant_record)
        };
        // `Field[S, F]` is `*FieldRecord[S, F]`; a `&self` method of the
        // record takes `&FieldRecord`, and a `&h` argument `&Field`.
        let mut t = ty;
        for _ in 0..2 {
            match pool.get(t) {
                TyData::Ref {
                    inner,
                    mutable: false,
                    ..
                } => {
                    if record(inner) {
                        return true;
                    }
                    t = inner;
                }
                _ => return false,
            }
        }
        false
    }
    fn fact_source(&self, def: DefId, args: TyList) -> Option<Body> {
        self.fact_origin_source(def, args)
    }
    /// The fact list type: the list `Facts.items` shares.
    fn fact_items_type(&self) -> Option<Ty> {
        let shared = self.data_fields(self.run.known.facts)?.first().copied()?;
        Some(match self.run.pool.get(shared) {
            TyData::Ref { inner, .. } => inner,
            _ => shared,
        })
    }
    fn fact_value_type(&self) -> Option<Ty> {
        Some(self.run.pool.intern_ty(&TyData::Adt(
            AdtId::Declared(self.run.known.facts),
            TyList::EMPTY,
        )))
    }
    fn fact_builder(&self) -> Option<hd_mono::facts::Builder> {
        let b = &self.run.known.boundary;
        Some(hd_mono::facts::Builder {
            start: b.list_with_capacity,
            push: b.push,
            forwards: std::sync::Arc::new([]),
        })
    }
    /// The start's instance at the fact list type, then each call it
    /// forwards to ([`hd_mono::facts::forwarded_call`]), once per run:
    /// read from the checked bodies, as the inliner may copy a callee at
    /// any step of that chain. Cost: one instantiated body per step; a
    /// step that repeats a call ends the walk.
    fn fact_start_forwards(&self) -> std::sync::Arc<[(DefId, TyList)]> {
        self.run
            .fact_forwards
            .get_or_init(|| {
                let mut out = Vec::new();
                let (Some(items), Some(builder)) = (
                    hd_mono::facts::SourceEnv::fact_items_type(self),
                    hd_mono::facts::SourceEnv::fact_builder(self),
                ) else {
                    return out.into();
                };
                let pool = &self.run.pool;
                let TyData::Adt(_, elems) = pool.get(items) else {
                    return out.into();
                };
                let from_list = self.run.known.boundary.from_list;
                let Some(chosen) = OptEnv::select_choice(self, from_list, items, elems) else {
                    return out.into();
                };
                let start = Callee::TraitMethod {
                    trait_: from_list,
                    method: builder.start,
                    self_ty: items,
                    targs: elems,
                    choice: chosen.choice(),
                };
                let mut node = hd_opt::inline::OptEnv::impl_target(self, &start);
                out.extend(node);
                while let Some(at) = node
                    && let Some(body) = self.checked_instance(at)
                    && let Some(next) = hd_mono::facts::forwarded_call(&body)
                    && next != at
                    && !out.contains(&next)
                {
                    out.push(next);
                    node = Some(next);
                }
                out.into()
            })
            .clone()
    }
    fn fact_type_hash(&self, ty: Ty) -> Hash128 {
        let names = self.run.names();
        hd_mono::layout::canon(
            &self.run.pool,
            &|def| names.path_hash(def),
            &mut lock(&self.run.own_canons),
            ty,
        )
    }
}

impl Env<'_> {
    pub(super) fn fact_origin_source(&self, def: DefId, args: TyList) -> Option<Body> {
        if !self.run.gates.runs(Step::FactProofs) {
            return None;
        }
        let (raw, _) = self.checked_body(def)?;
        let generated = matches!(
            hd_structure::generated_body(&self.run.names(), def),
            Some(hd_structure::GeneratedBody::Facts | hd_structure::GeneratedBody::Handle(_))
        );
        if !generated && raw.kind != hd_tir::BodyKind::Fact {
            return None;
        }
        Some(hd_mono::instantiate(
            &self.run.pool,
            self,
            def,
            args,
            Cow::Borrowed(raw),
            &|t, s, a| OptEnv::select_choice(self, t, s, a),
        ))
    }

    pub(super) fn folded_fact_find(
        &self,
        def: DefId,
        args: TyList,
        slot: Option<usize>,
        by_value: bool,
    ) -> StageResult<Option<hd_mono::facts::Folded>> {
        let Some(mut body) = self.fact_instance(def, args, slot, by_value)? else {
            return Ok(None);
        };
        self.mark_instance(&mut body, args);
        let body = self.own_passes(body, false)?.body;
        lock(&self.run.counters).uncached_owned += 1;
        Ok(Some(self.folded_lookup_body(body, None)))
    }

    fn fact_instance(
        &self,
        def: DefId,
        args: TyList,
        slot: Option<usize>,
        by_value: bool,
    ) -> StageResult<Option<Body>> {
        let k = &self.run.known;
        if !k.is_fact_lookup(def) {
            return Ok(None);
        }
        let ids = (k.list, k.index, k.option);
        let Some((body, hash)) =
            hd_opt::cleanup::fact_find_tir(self, def, args, slot, by_value, ids).transpose()?
        else {
            return Ok(None);
        };
        // Collection supplies this instance after learning the literal fact
        // slot. It still needs the same passes as any instantiated body.
        let (body, _) = hd_layout::cached_for_run(self.run.layout_key, || {
            self.finish_instance(body, args, hash)
        })?;
        Ok(Some(body))
    }

    pub(super) fn folded_fact_context(
        &self,
        def: DefId,
        args: TyList,
        context: &mut hd_mono::facts::Context<'_>,
    ) -> StageResult<Option<hd_mono::facts::Folded>> {
        use hd_mono::facts::SourceEnv;
        let Some((mut body, _)) = self.inlined_instance((def, args))? else {
            return Ok(None);
        };
        let parameter_count = hd_tir::ir::u32_of(hd_tir::own::params(&body).len());
        let defaults: Vec<_> = context
            .defaults
            .iter()
            .copied()
            .filter(|(p, _)| *p < parameter_count)
            .collect();
        if let Some(folded) =
            hd_mono::defaults::specialize(&body, &defaults, self.run.pool.target())
        {
            body = folded;
        }
        let promoted = hd_mono::defaults::promoted_mask(context.defaults);
        let mut params = context.params.to_vec();
        for (p, origin) in params.iter_mut().enumerate() {
            if promoted & (1 << p) != 0 {
                *origin = context.origins.reference(*origin);
            }
        }
        hd_mono::facts::prepare_sources(context.origins, context.sources, self, &body);
        let values = context.origins.analyze(
            &self.run.pool,
            &self.inlined_fact_shapes(),
            &|ty| self.fact_type_hash(ty),
            &body,
            &params,
            context.sources,
        );
        let mut sites = Vec::new();
        for call in 0..body.len() {
            let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(&body, call) else {
                continue;
            };
            if !self.run.known.is_fact_lookup(def) {
                continue;
            }
            let Some(&want) = self.run.pool.list_items(targs).last() else {
                continue;
            };
            let want = context
                .origins
                .type_identity(&|ty| self.fact_type_hash(ty), want);
            let Some(slot) = body
                .call_args(call)
                .first()
                .and_then(|&v| values.get(v as usize))
                .and_then(|&o| context.origins.find(o, want))
            else {
                continue;
            };
            let Some(copy) = self.fact_instance(def, targs, slot, false)? else {
                continue;
            };
            sites.push(hd_tir::inline::Site {
                call,
                copy,
                by_value: 0,
                by_ref: 0,
                places: 0,
                callee: false,
            });
        }
        if sites.is_empty() {
            return Ok(None);
        }
        let first_frame = body.inlined.frames.len();
        sites.reverse();
        hd_tir::inline::inline_calls(&mut body, sites)
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        let copies = |t| hd_tir::own::OwnCx::copies(self, t) == hd_tir::own::Tri::Yes;
        let payload = self.run.syms.intern("$payload");
        hd_opt::known_ctor::run(&mut body, &copies, payload)
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        if let Some(folded) =
            hd_mono::defaults::fold(&body, &|_| None, false, self.run.pool.target())
        {
            body = folded;
        }
        if context.defaults.contains(&hd_mono::defaults::EXCLUSIVE) {
            body.sub_flags[0] |= hd_tir::ir::sub_flags::EXCLUSIVE;
        }
        self.mark_instance(&mut body, args);
        if self.return_loan_layout(def, args).is_some() {
            hd_tir::own::return_loan::prepare(&mut body);
        }
        // Keep the base summary/lend mask; re-own before replaying its existing
        // argument promotion, so counted promoted inputs still arrive lent.
        let body = self.own_passes(body, false)?.body;
        lock(&self.run.counters).uncached_owned += 1;
        let body = if promoted != 0 {
            hd_tir::own::promote::promote(&body, promoted, |ty| match self.run.pool.get(ty) {
                TyData::Ref { inner, .. } => inner,
                _ => ty,
            })
        } else {
            body
        };
        Ok(Some(self.folded_lookup_body(body, Some(first_frame))))
    }

    /// Each synthesized lookup has exactly one direct downcast, of the
    /// element whose concrete type selected its slot. Record the final
    /// receiver after ownership and promotion have renumbered the rows.
    /// In a caller, only the newly inserted lookup frames have this proof.
    /// Older frames, nested callees and unrelated casts keep their checks.
    fn folded_lookup_body(&self, body: Body, first_frame: Option<usize>) -> hd_mono::facts::Folded {
        use hd_tir::ir::{INLINED, NONE, u32_of};
        // Copies append dense ranges. Direct copies name an older call
        // anchor. A nested copy's call belongs to a newly appended range.
        let frames = first_frame.map_or(&[][..], |start| &body.inlined.frames[start..]);
        let first = frames.first().map_or(NONE, |frame| INLINED | frame[0]);
        let mut generated = Vec::new();
        for &[_, len, callee, call] in frames {
            let lookup = call < first && self.run.known.is_fact_lookup(DefId::from_raw(callee));
            generated.resize(generated.len() + len as usize, lookup);
        }
        let mut concrete = Vec::new();
        for i in 0..body.len() {
            if body.tags[i] != Tag::Call {
                continue;
            }
            let anchor = body.anchor(u32_of(i));
            let proven = match first_frame {
                None => anchor & INLINED == 0,
                Some(_) => anchor
                    .checked_sub(first)
                    .is_some_and(|at| generated.get(at as usize) == Some(&true)),
            };
            if proven
                && let Some(Callee::Item { def, targs }) = body.callee(i)
                && ProgramEnv::intrinsic(self, def).as_deref() == Some("downcast_ref")
                && let Some(&ty) = self.run.pool.list_items(targs).first()
                && let Some(&receiver) = body.call_args(i).first()
                && (receiver as usize) < body.len()
            {
                concrete.push((receiver, ty));
            }
        }
        hd_mono::facts::Folded {
            body: std::sync::Arc::new(body),
            concrete,
        }
    }

    /// The folds and inlining a body takes before the ownership passes,
    /// for an item's own body and for one instance's
    /// (`ProgramEnv::instance_body`) alike: generated structure walks,
    /// then, in release, declaration facts and the constants they decide,
    /// then the inliner, then, where generated structure or facts folded or the pipeline holds
    /// `const_fold`, the decisions the result's own values decide (an
    /// inlined trait method's constant among them, #1518). The result's
    /// hash: the fold is a function of the inlined body and the pipeline,
    /// whose hash every code key carries.
    ///
    /// # Errors
    /// A compiler bug: scalar replacement's splice refused the body.
    pub(super) fn fold_and_inline(
        &self,
        body: &mut Body,
        args: TyList,
        hash: Hash128,
    ) -> StageResult<Hash128> {
        hd_opt::inline::rechoose_closed(self, body);
        self.promote_inputs(body)
            .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
        // A `Copy` type's builtin `clone` is its copy, a read the
        // ownership passes count as they count `let x = y`, never a call
        // (`ref.clone.copy`). Before the inliner, so a copied callee has
        // its reads too.
        let clone_read = self.clone_copy(body);
        let streamed_hash = if self.run.gates.runs(Step::StreamPieces) {
            self.stream_pieces(body, hash)
                .map_err(|e| NotImplemented::bug(Stage::Collect, e))?
        } else {
            None
        };
        let streamed = streamed_hash.is_some();
        let hash = streamed_hash.unwrap_or(hash);
        let structure = hd_opt::structure_specialize::specialize_calls(self, body, hash);
        let facts = hd_opt::fact_specialize::specialize_calls(self, body, structure);
        // Generated structure accessors and declaration facts can both
        // expose constant decisions before the general folding pipeline.
        let decided = facts != hash;
        // A copied structure traversal is an inlined body like any other.
        let walk_copied = structure != hash;
        // A selected hook can expose new builtin copies. Visit the
        // resulting body once, before ordinary call inlining.
        let clone_read = (self.run.gates.runs_on(
            Step::CloneCopyWalk,
            fact::of(&[(walk_copied, fact::WALK_COPIED)]),
        ) && self.clone_copy(body))
            || clone_read;
        let inlined_hash = self.inline(body, args, facts)?;
        let inlined = streamed || walk_copied || inlined_hash != facts;
        // Inlining substitutes a known handle for a callee's parameter, so
        // a lookup the callee made is now foldable here (#3337).
        let hash = if inlined_hash == facts {
            inlined_hash
        } else {
            hd_opt::fact_specialize::specialize_calls(self, body, inlined_hash)
        };
        let decided = decided || hash != inlined_hash;
        let cleanup = Cleanup::Instance {
            inlined,
            decided,
            clone_read,
        };
        self.clean(body, cleanup, hash)
    }

    /// Instance `(def, args)` as collection keys it ([`Node`]).
    pub(super) fn node(&self, def: DefId, args: TyList) -> Node {
        (def, hd_mono::rowless(&self.run.pool, self, def, args))
    }

    fn supplied_walk_node(&self, callee: &Callee) -> Option<Node> {
        let Callee::TraitMethod { method, .. } = *callee else {
            return None;
        };
        let names = self.run.names();
        if names.paths.segment(hd_base::PathId::from_raw(method.raw())) != "walk" {
            return None;
        }
        self.supplied_builtin_node(callee)
    }

    fn supplied_builtin_node(&self, callee: &Callee) -> Option<Node> {
        let Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            targs,
            choice: (ChoiceKind::Builtin | ChoiceKind::Bound, _),
        } = *callee
        else {
            return None;
        };
        if trait_ != self.run.known.structure || self.is_open(self_ty) {
            return None;
        }
        let types = self.run.pool.types();
        let (universe, global) = self.solving();
        let mut cx = SolveCx {
            pool: types,
            env: &ParamEnv::default(),
            universe,
            impls: self.impls,
            decls: self,
            body_memo: &mut BodyMemo::default(),
            global,
        };
        let tref = TraitRef {
            trait_,
            self_ty,
            args: TyList::EMPTY,
        };
        if !matches!(
            TableSolver.select(&mut cx, ConcreteTraitRef(tref)).ok()?,
            Selection::Builtin(_)
        ) {
            return None;
        }
        let args = self
            .run
            .pool
            .list(&[&[self_ty], self.run.pool.list_items(targs)].concat());
        Some(self.node(method, args))
    }

    fn supplied_walk_family(
        &self,
        (def, args): Node,
    ) -> Option<std::sync::Arc<super::SuppliedFamily>> {
        let names = self.run.names();
        let path = hd_base::PathId::from_raw(def.raw());
        if names.paths.parent(path).raw() != self.run.known.structure.raw()
            || names.paths.segment(path) != "walk"
        {
            return None;
        }
        let items = self.run.pool.list_items(args);
        let &target = items.first()?;
        self.supplied_walk_node(&Callee::TraitMethod {
            trait_: self.run.known.structure,
            method: def,
            self_ty: target,
            targs: self.run.pool.list(&items[1..]),
            choice: (ChoiceKind::Builtin, 0),
        })?;
        let family = self.raw_supplied_family(def, target).ok()??;
        (family.bodies.first()?.item == def).then_some(family)
    }

    /// The generated family and the index of the body that instance
    /// `(def, args)` runs, where `def` is a `Structure` method or a hidden
    /// tuple factory: collection chose it as supplied at self type
    /// `args[0]` (`hd_mono` `supplied_target`, a `dbg` body's private
    /// structure included), so no selection is asked again here. `None`
    /// for any other item. Cost: one family probe
    /// (`raw_supplied_family`, memoized per method and self type).
    fn supplied_member(
        &self,
        (def, args): Node,
    ) -> Option<(std::sync::Arc<super::SuppliedFamily>, usize)> {
        let &target = self.run.pool.list_items(args).first()?;
        let family = self.raw_supplied_family(def, target).ok()??;
        let at = *family.index.get(&def)?;
        Some((family, at))
    }

    /// The supplied family and member index of instance `node` when it is
    /// one of a family's generated handle factories, which has no checked
    /// body ([`Self::supplied_member`]). Cost: one name lookup, then one
    /// memoized family probe.
    pub(super) fn generated_handle(
        &self,
        node: Node,
    ) -> Option<(std::sync::Arc<super::SuppliedFamily>, usize)> {
        if !matches!(
            hd_structure::generated_body(&self.run.names(), node.0),
            Some(hd_structure::GeneratedBody::Handle(_))
        ) {
            return None;
        }
        self.supplied_member(node)
    }

    /// The instance a call runs, where the call names one: a direct
    /// call's callee at its type arguments, or a trait call's impl method
    /// where the call is chosen as an impl.
    fn callee_node(&self, callee: &Callee) -> Option<Node> {
        let (def, args) = match *callee {
            Callee::Item { def, targs } => (def, targs),
            Callee::TraitMethod { .. } => {
                if let Some(node) = self.supplied_walk_node(callee) {
                    return Some(node);
                }
                self.impl_target(callee)?
            }
        };
        Some(self.node(def, args))
    }

    /// The template of a lifted generic local function's instance at
    /// `args` ([`Self::lifted_subs`]): `generic` pruned to that
    /// function, made once per item and function; `None` for an item's
    /// own instance.
    fn lifted_template(
        &self,
        def: DefId,
        args: TyList,
        generic: &Body,
    ) -> Option<std::sync::Arc<Body>> {
        self.lifting(def, generic);
        let ts = self.lifted_subs(def, args);
        let &first = ts.first()?;
        let mut memo = lock(&self.run.lifted);
        memo.entry((def, first))
            .or_insert_with(|| {
                (hd_tir::ir::function_template(generic, &ts).ok()).map(std::sync::Arc::new)
            })
            .clone()
    }

    /// The generic local functions of item `def`, with checked body
    /// `generic`, once per run (`hd_tir::ir::Lifting`).
    fn lifting(&self, def: DefId, generic: &Body) -> std::sync::Arc<hd_tir::ir::Lifting> {
        let pool = &self.run.pool;
        let mut liftings = lock(&self.run.liftings);
        let entry = liftings.entry(def);
        let lifting =
            entry.or_insert_with(|| std::sync::Arc::new(hd_tir::ir::Lifting::new(generic, pool)));
        lifting.clone()
    }

    /// A lifted generic local function's own body shows as `path#k` in
    /// the own and WAT views.
    fn render_lifted(&self, (def, args): Node, owned: &Body) {
        if self.run.host.render_tir.is_empty() {
            return;
        }
        for k in self.lifted_subs(def, args) {
            let k = u16::try_from(k).unwrap_or(u16::MAX);
            self.run.render_own(self.p, def, k, owned, false);
        }
    }

    /// The lifted generic local functions instance `(def, args)` is the
    /// code of, once its template's shape is known (`hd_tir::ir::Lifting`).
    fn lifted_subs(&self, def: DefId, args: TyList) -> Vec<usize> {
        let pool = &self.run.pool;
        let Some(lifting) = lock(&self.run.liftings).get(&def).cloned() else {
            return Vec::new();
        };
        let owner = ProgramEnv::generics_owner(self, def);
        let skip = ProgramEnv::parent(self, owner).map_or(0, |p| p.1);
        let items = pool.list_items(args);
        let bound = |index: u32| {
            let param = hd_types::ParamRef {
                owner,
                index: u16::try_from(index).unwrap_or(u16::MAX),
            };
            items
                .get(skip + index as usize)
                .is_some_and(|&t| pool.get(t) != TyData::Param(param))
        };
        lifting.targets(&bound)
    }

    /// Instance `node`'s body before the passes: an item's own body, or a
    /// generic item's at its type arguments (`hd_mono::instantiate`: its
    /// types substituted, its bound calls chosen as impl or builtin
    /// calls); then folded and inlined
    /// ([`Env::fold_and_inline`]). A non-generic item's own body is its
    /// one instance's. Dev and release run these stages in one order.
    ///
    /// # Errors
    /// [`Env::fold_and_inline`]'s.
    pub(super) fn inlined_instance(&self, node: Node) -> StageResult<Option<(Body, Hash128)>> {
        let _span = super::phase("collect: inline");
        // The inliner asks a referent's layout per call site: once per run instead.
        hd_layout::cached_for_run(self.run.layout_key, || self.instance_uncached(node))
    }

    /// Item `def`'s checked body at `args`, before any pass: its source
    /// body instantiated as collection chooses its trait calls. `None`
    /// for a compiler-supplied member, an intrinsic, or no body.
    fn checked_instance(&self, (def, args): Node) -> Option<Body> {
        if self.supplied_member((def, args)).is_some() || ProgramEnv::intrinsic(self, def).is_some()
        {
            return None;
        }
        let (generic, _) = self
            .run
            .lazy_body(self.p, def)
            .and_then(|b| self.run.decode(b))?;
        if args == TyList::EMPTY {
            return Some(generic.clone());
        }
        Some(hd_mono::instantiate(
            &self.run.pool,
            self,
            def,
            args,
            Cow::Borrowed(generic),
            &|t, s, a| OptEnv::select_choice(self, t, s, a),
        ))
    }

    /// Whether `def` is an intrinsic other than a `std.simd` one, whose
    /// instances have no body here: its source body is a placeholder, and
    /// collection writes and owns any body one runs (a `dbg` body,
    /// `ProgramEnv::dbg_body`). So none is stored or looked up.
    fn collection_writes(&self, def: DefId) -> bool {
        ProgramEnv::intrinsic(self, def).is_some_and(|k| !hd_tir::ir::simd_key(&k))
    }

    /// [`Env::inlined_instance`] without the run's layout cache in place.
    fn instance_uncached(&self, (def, args): Node) -> StageResult<Option<(Body, Hash128)>> {
        // A compiler-supplied method's or factory's instance runs its
        // generated body at the instance's arguments; an intrinsic with
        // none has no instance body here (its source body is a
        // placeholder, and collection supplies a `dbg` body itself). A
        // `std.simd` intrinsic's body is its reference body.
        let supplied = self.supplied_member((def, args));
        if supplied.is_none() && self.collection_writes(def) {
            return Ok(None);
        }
        let walk = supplied.is_some() && self.supplied_walk_family((def, args)).is_some();
        let (generic, hash) = if let Some((family, at)) = &supplied {
            (&family.bodies[*at], family.hash)
        } else {
            let Some((raw, hash)) = self
                .run
                .lazy_body(self.p, def)
                .and_then(|b| self.run.decode(b))
            else {
                return Ok(None);
            };
            (raw, *hash)
        };
        // A lifted generic local function's instance starts from its own
        // template, so it costs the function, not its item.
        let lifted = (supplied.is_none() && args != TyList::EMPTY)
            .then(|| self.lifted_template(def, args, generic))
            .flatten();
        let generic = lifted.as_deref().unwrap_or(generic);
        let mut body = if args == TyList::EMPTY {
            generic.clone()
        } else {
            lock(&self.run.counters).instances_built += 1;
            // A private template's own `Structure` calls are the
            // compiler's walk at its receiver, as collection chooses them
            // for its methods alone (`private_structure`).
            let (private, structure) = ProgramEnv::private_templates(self);
            let walk = private
                .iter()
                .any(|&(own, ..)| own == def)
                .then_some(structure);
            let generic = Cow::Borrowed(generic);
            hd_mono::instantiate(&self.run.pool, self, def, args, generic, &|t, s, a| {
                if walk == Some(t) {
                    return Some(Chosen::Builtin(0));
                }
                OptEnv::select_choice(self, t, s, a)
            })
        };
        if supplied.is_some() && !walk {
            // A generated body's places are rooted at their locals, as the
            // checker roots its own (`Env::owned_generated`).
            Self::root(&mut body, None);
        }
        let hash = if walk || OptEnv::generated_structure_walk(self, def) {
            hd_opt::structure_specialize::specialize_shared_walk(self, &mut body, hash)
        } else if supplied.as_ref().is_some_and(|(_, at)| {
            *at == 0
                && self
                    .run
                    .names()
                    .paths
                    .segment(hd_base::PathId::from_raw(def.raw()))
                    == "build"
        }) || OptEnv::generated_structure_build(self, def)
        {
            hd_opt::structure_specialize::specialize_shared_build(self, &mut body, hash)
        } else {
            hash
        };
        self.finish_instance(body, args, hash).map(Some)
    }

    /// Process one concrete body, whether instantiated from a template or
    /// synthesized during collection. The caller supplies the layout cache.
    fn finish_instance(
        &self,
        mut body: Body,
        args: TyList,
        hash: Hash128,
    ) -> StageResult<(Body, Hash128)> {
        // The instance's own capture modes, before the inliner records
        // the shared ones (`hd_tir::own::copy_captures`).
        if args != TyList::EMPTY {
            hd_tir::own::copy_captures(&mut body, self);
        }
        let hash = self.fold_and_inline(&mut body, args, hash)?;
        Ok((body, hash))
    }

    /// Generic instance `node`'s body after the passes
    /// (`ProgramEnv::instance_body`), owned once by the bottom-up walk
    /// ([`Run::owned_bottom_up`]), or taken from the store there in dev;
    /// `None` when it has no body. One the walk left unowned is built
    /// here again, to report the passes' refusal.
    pub(super) fn owned_instance(&self, node: Node) -> StageResult<Option<std::sync::Arc<Body>>> {
        let instances = &self.run.instances;
        if !lock(instances).contains_key(&node) {
            self.run.owned_bottom_up(self.p, node);
        }
        if let Some(owned) = lock(instances).get(&node).cloned().flatten() {
            self.render_lifted(node, &owned);
            return Ok(Some(owned));
        }
        let _work = OwnWork::enter();
        let Some((body, hash)) = self.inlined_instance(node)? else {
            return Ok(None);
        };
        let owned = std::sync::Arc::new(self.own_inlined(body, hash, node.1)?.0);
        self.render_lifted(node, &owned);
        Ok(Some(owned))
    }

    /// The reference parameters `body` hands to a call, whole or as a part
    /// of their referent (`hd_tir::own::forwarded_local`), at a position
    /// the callee's exclusive copy relies on: the caller needs a copy of its
    /// own to pass that exclusivity on (`hd_tir::own::exclusive_call`).
    fn forwarded_relies(&self, body: &Body) -> u64 {
        let Some(all) = &self.run.summaries else {
            return 0;
        };
        if !matches!(
            body.kind,
            hd_tir::BodyKind::Fn | hd_tir::BodyKind::DeriveInstance
        ) {
            return 0;
        }
        let params = hd_tir::own::params(body);
        let mut out = 0;
        for i in 0..body.len() {
            if body.tags[i] != Tag::Call {
                continue;
            }
            let Some(mask) = body
                .callee(i)
                .and_then(|c| self.callee_node(&c))
                .and_then(|node| all.exclusive(self.run, node))
                .map(|e| e.0)
            else {
                continue;
            };
            for (k, &arg) in body.record(body.data[i][1]).iter().enumerate().take(64) {
                let Some(r) = hd_tir::ir::Ref(arg).as_inst().map(|r| r.0 as usize) else {
                    continue;
                };
                if mask & (1 << k) == 0 {
                    continue;
                }
                let at = hd_tir::own::forwarded_local(body, r)
                    .and_then(|l| params.iter().position(|&x| x == l));
                if let Some(q) = at
                    && self.local_ref_param(body.item, q, params.len())
                {
                    out |= 1 << q;
                }
            }
        }
        out
    }

    /// Marks `body`, about to be owned as instance `(body.item, args)`, an
    /// instance body (`hd_tir::ir::Body::instance`), which holds no
    /// generic form (invariant 24, checked with the passes' output by
    /// `hd_tir::ir::verify_owned`): a generic item's at its type arguments, a non-generic item's own
    /// body with no copy. A generic item's own body keeps its template mark.
    /// A facts body that names none of its owner's type parameters is
    /// not one: a generic function's facts body builds its decorators'
    /// values, and collection reaches it with no type arguments
    /// (`facts_of(first)`) as its one instance, so it is marked and
    /// verified like a non-generic body. A generic data type's structure
    /// member facts name its parameters and are reached at its arguments.
    /// Cost: one pass over the body; the item's generics once.
    pub(super) fn mark_instance(&self, body: &mut Body, args: TyList) {
        let owner = ProgramEnv::generics_owner(self, body.item);
        let pool = &self.run.pool;
        let closed_fact = || {
            body.kind == hd_tir::BodyKind::Fact
                && !body
                    .ty
                    .iter()
                    .chain(&body.local_ty)
                    .chain(body.consts.iter().map(|(t, _)| t))
                    .any(|&t| pool.has_param(t))
        };
        if args == TyList::EMPTY
            && !ProgramEnv::generic_rows(self, owner).is_empty()
            && !closed_fact()
        {
            return;
        }
        // A generic instance's types were closed as they were substituted;
        // a non-generic body may still name an opaque result, and the
        // inliner may have copied one in: each is opened here, once, so
        // no pass after this one substitutes.
        // A trait call chosen through an opaque result's bound is chosen
        // again at its opened receiver, as an instance's calls are
        // (`hd_mono::instantiate`).
        if hd_mono::close_body(&self.run.pool, self, body) {
            hd_tir::inline::rechoose(body, &|t, s, a| OptEnv::select_choice(self, t, s, a));
        }
        // A body with generic local functions keeps its own part, each
        // function being an instance of its own (`hd_tir::ir::lift`,
        // #2180). A malformed body is left as it is, and the instance
        // verifier rejects it.
        if let Ok(Some(own)) = hd_tir::ir::item_template(body) {
            *body = own;
        }
        body.instance = true;
    }

    /// Inlined body `body` of instance `(body.item, args)`, with hash
    /// `hash` (`hd_opt::inline::inline_calls`), after the ownership
    /// passes, and its hash, which changes with them; in release, its
    /// summary is recorded.
    fn own_inlined(
        &self,
        mut body: Body,
        hash: Hash128,
        args: TyList,
    ) -> StageResult<(Body, Hash128)> {
        let _span = super::phase("collect: own passes");
        let node = (body.item, args);
        self.run.register(node);
        if !self.task.rechecks() {
            let path = self.run.names().path(body.item);
            let mut counters = lock(&self.run.counters);
            let owned = if args == TyList::EMPTY {
                &mut counters.bodies_owned
            } else {
                &mut counters.instances_owned
            };
            owned.push(path);
        }
        self.mark_instance(&mut body, args);
        #[cfg(feature = "testing")]
        test_hooks::observe_call_effects(self, &body);
        if self.return_loan_layout(body.item, args).is_some() {
            hd_tir::own::return_loan::prepare(&mut body);
        }
        // Release: a body with a `&T` or `&mut T` parameter is kept as it
        // is before the passes, for an exclusive copy (#1118).
        let n = hd_tir::own::params(&body).len();
        let plain = (self.run.summarizes()
            && (0..n).any(|k| self.local_ref_param(body.item, k, n)))
        .then(|| body.clone());
        let Passed {
            body,
            summary,
            relies,
            fields,
        } = self.own_passes(body, self.run.summarizes())?;
        if let (Some(all), Some(fields)) = (&self.run.summaries, fields)
            && !lock(&all.cycle).contains_key(&node)
        {
            all.recorded.set_fields(node, fields);
        }
        let relies = relies | self.forwarded_relies(&body);
        if let (Some(all), Some(mut plain)) = (&self.run.summaries, plain)
            && relies != 0
        {
            plain.sub_flags[0] |= hd_tir::ir::sub_flags::EXCLUSIVE;
            let Passed {
                body: excl, relies, ..
            } = self.own_passes(plain, false)?;
            if !self.task.rechecks() {
                lock(&self.run.counters).uncached_owned += 1;
            }
            let relies = relies | self.forwarded_relies(&excl);
            if relies != 0 {
                let copy = std::sync::Arc::new(excl);
                all.recorded.set_exclusive(node, (relies, copy));
            }
        }
        if let (Some(all), Some(mut s)) = (&self.run.summaries, summary) {
            s.writes = (all.recorded.memory(self.run, node))
                .is_none_or(hd_tir::own::memory_effects::Writes::any);
            // The passes add no write the walk before them missed.
            if !s.writes && (self.run.checked() || cfg!(debug_assertions)) {
                let path = self.run.names().path(body.item);
                assert!(
                    // Recheck the same conditional generated-handle effects
                    // after ownership has inserted explicit operations.
                    !effects::writes_after_ownership(self, &body, node),
                    "{path}: writes after the passes"
                );
            }
            lock(&all.by_item).insert(node, s);
            // What it lends: a recursive component's member its fixed
            // point, which its callers inside the component read; nothing
            // emitted glue calls with owned arguments (the runtime and a
            // host boundary codec's items); and no bit the passes already
            // read as kept.
            let item = body.item;
            let glue = self.called_by_glue(item);
            let n = hd_tir::own::params(&body).len().min(64);
            // A reader's first answers, each recorded.
            let read: Vec<_> = (0..hd_tir::ir::u32_of(n))
                .map(|k| all.recorded.read(self.run, node, k))
                .collect();
            let mut lent = !s.kept
                & u64::MAX
                    .checked_shr(64 - hd_tir::ir::u32_of(n))
                    .unwrap_or(0);
            if glue {
                lent = 0;
            }
            if let Some(fixed) = self.task.assumed(node) {
                // The fixed point holds of the passes' last run.
                assert!(
                    fixed & s.kept == 0,
                    "{}: keeps a parameter its component lends",
                    self.run.names().path(item)
                );
                lent = fixed;
            }
            for (k, &first) in read.iter().enumerate() {
                if first == Some(false) {
                    lent &= !(1 << k);
                }
            }
            if lent != 0 {
                all.recorded.set_lent(node, lent);
            }
        }
        let mut k = StableHasher::new("own-passes");
        k.hash(hash);
        Ok((body, k.finish()))
    }

    /// Release (`crates/hd_opt/DESIGN.md` §9, "Who reads them"): whether every caller
    /// passes parameter `k` of instance
    /// `node` with no count, as its summary lends it. The first answer
    /// stays, so a caller's passes and its emission agree; one read before
    /// the record is no.
    fn summary_lends(&self, node: Node, k: usize) -> bool {
        let Some(all) = &self.run.summaries else {
            return false;
        };
        let lends = |m| {
            hd_tir::own::ParameterMode::Owned.with_lends(m, k) == hd_tir::own::ParameterMode::Lent
        };
        if let Some(m) = self.task.assumed(node) {
            return lends(m);
        }
        all.recorded.lends(self.run, node, hd_tir::ir::u32_of(k))
    }

    /// Whether emitted glue calls `item` with owned arguments, so it lends
    /// nothing: a runtime function emitted code calls, an entry's status
    /// function, or a host boundary codec.
    fn called_by_glue(&self, item: DefId) -> bool {
        self.run.glue_items().contains(&item)
    }

    /// Release (#1289, #1232): the borrows of each member of recursive component
    /// `members`, whose inlined bodies are `bodies`, by Lean 4's borrow
    /// inference: every member starts borrowing each value parameter that
    /// may hold a count, and the passes run over each member with calls inside
    /// the component lending what is assumed. A parameter the body keeps
    /// is dropped from the assumption, until no member keeps an assumed
    /// one. Dropping a parameter only makes calls pass owned, which keeps
    /// more, so the bits only fall and the loop ends. A member with no
    /// inlined body, one the passes refuse, one that suspends, and one
    /// glue calls ([`Env::called_by_glue`]) borrow nothing, as does a
    /// parameter a caller's passes already read as kept.
    pub(super) fn component_borrows(
        &self,
        members: &[Node],
        bodies: &Decoded,
    ) -> HashMap<Node, u64> {
        let mut assume: HashMap<Node, u64> = HashMap::default();
        let Some(all) = &self.run.summaries else {
            return assume;
        };
        for &m in members {
            let mut mask = 0;
            if let Some((b, ..)) = bodies.get(&m)
                && !self.called_by_glue(m.0)
                && !ProgramEnv::suspends(self, m.0)
            {
                let params = hd_tir::own::params(b);
                for (k, &l) in params.iter().enumerate().take(64) {
                    let kept_before = all.recorded.read(self.run, m, hd_tir::ir::u32_of(k));
                    if self.counted(b.local_ty[l as usize])
                        && self.received(m.0, k, params.len()) == Pass::Owned
                        && kept_before != Some(false)
                    {
                        mask |= 1 << k;
                    }
                }
            }
            assume.insert(m, mask);
        }
        self.task.assume(assume.clone());
        let mut fell = true;
        while fell {
            fell = false;
            for &m in members {
                let a = assume[&m];
                if a == 0 {
                    continue;
                }
                let kept = bodies
                    .get(&m)
                    .and_then(|(b, ..)| self.trial_kept(b.clone()))
                    .unwrap_or(u64::MAX);
                if a & kept != 0 {
                    assume.insert(m, a & !kept);
                    self.task.assume_member(m, a & !kept);
                    fell = true;
                }
            }
        }
        self.task.assume(HashMap::default());
        assume
    }

    /// The kept bits of `body` after a run of the passes alone, with no
    /// verification and nothing recorded ([`Env::component_borrows`]);
    /// `None` when the passes refuse it or it has no summary.
    fn trial_kept(&self, mut body: Body) -> Option<u64> {
        let mut scratch = SCRATCH.with(RefCell::take);
        if body.anchors.is_empty() {
            body.anchors = (0..hd_tir::ir::u32_of(body.len())).collect();
        }
        self.root_across_pure_calls(&mut body);
        let kept = hd_layout::cached_for_run(self.run.layout_key, || {
            hd_tir::own::run(&mut body, self, &mut scratch).ok()?;
            hd_tir::own::summary(&body, self, &scratch, None).map(|s| s.kept)
        });
        SCRATCH.with(|s| *s.borrow_mut() = scratch);
        kept
    }

    /// Read the original checked body once, without entering an ownership
    /// once-cell. Recursive callers therefore observe the same contract.
    pub(super) fn return_loan_shape(&self, item: DefId) -> Option<u8> {
        if !self.run.summarizes()
            || self.called_by_glue(item)
            || ProgramEnv::suspends(self, item)
            || self.intrinsic(item).is_some()
        {
            return None;
        }
        let cell = lock(&self.run.own_return_shapes)
            .entry(item)
            .or_default()
            .clone();
        *cell.get_or_init(|| {
            self.run
                .lazy_body(self.p, item)
                .and_then(|lazy| self.run.decode(lazy))
                .and_then(|(body, _)| hd_tir::own::return_loan::parameter(body))
        })
    }

    /// [`Env::return_loan_layout`] of `node`, at its type arguments
    /// `args`, once per run.
    fn memo_return_loan(&self, node: Node, args: TyList) -> Option<u8> {
        let item = node.0;
        let run = self.run.layout_key;
        if let Some(known) = thread_facts(run, |f| f.return_layouts.get(&node).copied()) {
            return known;
        }
        let cell = lock(&self.run.own_return_layouts)
            .entry(node)
            .or_default()
            .clone();
        let answer = *cell.get_or_init(|| {
            let parameter = self.return_loan_shape(item)?;
            let signature = self.sig(item)?;
            let declared = self.param_ty(signature, usize::from(parameter));
            let ty = hd_mono::subst(&self.run.pool, self, item, args, declared);
            let ret = hd_mono::subst(&self.run.pool, self, item, args, self.low(signature.ret));
            (self.counted(ret)
                && self.copies(ret) == Tri::Yes
                && self.holds_drop(ret) == Tri::No
                && self.counted(ty)
                && self.copies(ty) == Tri::Yes
                && self.holds_drop(ty) == Tri::No)
                .then_some(parameter)
        });
        thread_facts(run, |f| f.return_layouts.insert(node, answer));
        answer
    }

    pub(super) fn lent_mask(&self, node: Node) -> u64 {
        self.declared_lends(node)
            | (self.run.summaries.as_ref())
                .and_then(|all| all.recorded.lent(self.run, node))
                .unwrap_or(0)
    }

    /// What `node` receives lent, decided once after the whole-program
    /// pass (`Env::own_program`); collection puts it on each call
    /// (`hd_mono::Collected::decide_lending`). The decision only turns a
    /// lend into an owned pass, never the reverse: every answer read
    /// before it lends at least what it lends. Those answers are the
    /// summary's mask ([`Env::lent_mask`], which `keeps` and the inliner
    /// read) and each first reader's ([`Env::summary_lends`], which the
    /// passes read). A summary drops each parameter a first reader read as
    /// owned, and `own_program` only clears bits. A call compiled to lend
    /// an argument the decision passes owned gives it a count of its own
    /// at emission (`Em::arg_src`). The inliner's answers end the same way:
    /// a copy it admitted replaces the call, and a call it keeps is such a
    /// call. The reverse would move a value the callee only borrows. A
    /// checked build asserts the rule.
    pub(super) fn decided_lent_mask(&self, node: Node) -> u64 {
        let fixed = self.declared_lends(node);
        let Some(all) = &self.run.summaries else {
            return fixed;
        };
        let program = all.recorded.program_lent(node).unwrap_or(0);
        if self.run.checked() {
            let summary = fixed | all.recorded.summary_lent(node).unwrap_or(0);
            let read_owned = all.recorded.read_owned(self.run, node, program);
            assert!(
                program & !summary == 0 && read_owned == 0,
                "{}: lending decided after collection lends {program:#x}, more than \
                 read before it: summary {summary:#x}, first read as owned {read_owned:#x}",
                self.run.names().path(node.0)
            );
        }
        fixed | program
    }

    /// A default body's earlier arguments that do not copy, which it
    /// borrows from its call (`crates/hd_tir/DESIGN.md` invariant 15): the
    /// call passes them lent in every build, and the body moves none.
    fn default_borrows(&self, (def, args): Node) -> u64 {
        let Some((body, _)) = self.checked_body(def) else {
            return 0;
        };
        if body.kind != hd_tir::BodyKind::Default {
            return 0;
        }
        let pool = &self.run.pool;
        hd_tir::own::params(body)
            .iter()
            .take(64)
            .enumerate()
            .filter(|&(_, &l)| {
                let ty = hd_mono::subst(pool, self, def, args, body.local_ty[l as usize]);
                self.copies(ty) != Tri::Yes
            })
            .fold(0, |mask, (k, _)| mask | 1 << k)
    }

    /// Release (#1151): `def`'s promoted copy at `args` and the parameters
    /// it takes by value: each `&T` parameter whose referent at `args`
    /// is small (`hd_layout::facts::lent_referent`; a counted one is lent
    /// with no count)
    /// and that the owned body only reads through
    /// (`hd_tir::own::promote::read_only_params`). With `exclusive`, the
    /// copy of `def`'s exclusive copy (`sub_flags::EXCLUSIVE`), for a call
    /// that may run both. Only the parameters in `want` (those whose
    /// arguments the call may pass by value) are candidates, and of those
    /// a counted referent's only in `held` (those whose locals the passes
    /// keep alive over the call). None for a suspending item, or when the
    /// pipeline does not promote.
    pub(super) fn promoted_copy(
        &self,
        def: DefId,
        args: TyList,
        exclusive: bool,
        (want, held): (u64, u64),
    ) -> Option<Exclusive> {
        let all = self
            .run
            .summaries
            .as_ref()
            .filter(|_| self.run.gates.runs(Step::ArgPromote))?;
        let at = (def, args, exclusive, want, held);
        if let Some(hit) = lock(&all.promoted).get(&at) {
            return hit.clone();
        }
        let out = self.promote(def, args, exclusive, (want, held));
        lock(&all.promoted).insert(at, out.clone());
        out
    }

    fn promote(
        &self,
        def: DefId,
        args: TyList,
        exclusive: bool,
        (want, held): (u64, u64),
    ) -> Option<Exclusive> {
        if ProgramEnv::suspends(self, def) {
            return None;
        }
        // A copy of the body the instance runs, its instance body or its
        // exclusive copy, whose summary decides how a call passes the rest.
        let node = self.node(def, args);
        let excl = exclusive.then(|| self.run.summaries.as_ref()?.exclusive(self.run, node));
        let instance;
        let b = match &excl {
            Some(e) => &*e.as_ref()?.1,
            None if node.1 == TyList::EMPTY => ProgramEnv::body(self, def)?,
            None => {
                instance = self.owned_instance(node).ok().flatten()?;
                &*instance
            }
        };
        let pool = &self.run.pool;
        let params = hd_tir::own::params(b);
        let mut candidates = 0;
        for (k, &l) in params.iter().enumerate().take(64) {
            // An instance body's local types are its own, closed.
            let t = b.local_ty[l as usize];
            // A counted referent is lent with no count, which needs its
            // local alive over the call.
            let counted = hd_layout::facts::promotable_referent(pool, self, t).is_none();
            if hd_layout::facts::lent_referent(pool, self, t).is_some()
                && (!counted || held & (1 << k) != 0)
            {
                candidates |= 1 << k;
            }
        }
        let mask =
            hd_tir::own::promote::read_only_params(b, candidates & want, &|c| self.call_reads(c));
        if mask == 0 {
            return None;
        }
        let referent = |t: Ty| match pool.get(t) {
            TyData::Ref { inner, .. } => inner,
            _ => t,
        };
        let copy = hd_tir::own::promote::promote(b, mask, referent);
        Some((mask, std::sync::Arc::new(copy)))
    }

    /// The callee scan: the instances whose summaries inlined body
    /// `body`'s calls read, once each in call order
    /// ([`Env::callee_node`]). Only items with a body of their own, at
    /// type arguments that name no parameter: a generic body's call of
    /// an open instance reads no summary.
    fn summarized_callees(&self, body: &Body) -> Vec<Node> {
        let (mut out, mut seen) = (Vec::new(), hd_base::HashSet::default());
        for i in (0..body.len()).filter(|&i| {
            matches!(
                body.tags[i],
                hd_tir::ir::Tag::Call | hd_tir::ir::Tag::DefaultCall
            )
        }) {
            // A default argument's record starts with its function and
            // the call's type arguments.
            let node = if body.tags[i] == hd_tir::ir::Tag::DefaultCall {
                let r = body.record(body.data[i][0]);
                r.first()
                    .zip(r.get(1))
                    .map(|(&d, &l)| self.node(DefId::from_raw(d), TyList(l)))
            } else {
                body.callee(i).and_then(|c| self.callee_node(&c))
            };
            if let Some(n) = node
                && self.intrinsic(n.0).is_none()
                && (self.run.lazy_body(self.p, n.0).is_some()
                    || self.supplied_walk_family(n).is_some())
                && !self
                    .run
                    .pool
                    .list_items(n.1)
                    .iter()
                    .any(|&t| self.is_open(t))
                && seen.insert(n)
            {
                out.push(n);
            }
        }
        out
    }
}

thread_local! {
    /// The bodies each running [`reading`] call has read, innermost last.
    static READS: RefCell<Vec<Vec<DefId>>> = const { RefCell::new(Vec::new()) };
    /// Whether this thread is owning a component: a nested
    /// [`Run::owned_bottom_up`] then stays on it, so no other component's
    /// job runs inside this one.
    static OWNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether this thread is doing ownership work ([`OwnWork`]).
    static OWN_WORK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's copies of the run's read-mostly answers it has read
    /// ([`ThreadFacts`]).
    static THREAD_FACTS: RefCell<ThreadFacts> = RefCell::new(ThreadFacts::default());
}

/// Marks this thread as doing ownership work until dropped, panic or not:
/// a walk ([`Run::owned_bottom_up`]), a component's members, or a body's
/// inlining and passes. Ownership work sees each closure type as its
/// signature's function value (`Env::closure_repr`), so what it makes is
/// the same whatever was owned before it or on another thread (#2485).
pub(super) struct OwnWork(bool);

impl OwnWork {
    pub(super) fn enter() -> Self {
        Self(OWN_WORK.replace(true))
    }

    /// Whether this thread is doing ownership work.
    pub(super) fn active() -> bool {
        OWN_WORK.get()
    }
}

impl Drop for OwnWork {
    fn drop(&mut self) {
        OWN_WORK.set(self.0);
    }
}

/// What the owner of a component keeps while its passes run (#3303), on
/// the [`Env`] they run with rather than on the thread: while a recursive
/// component is owned, each member's borrows, which
/// [`Env::summary_lends`] answers without recording; assumed while its
/// fixed point runs ([`Env::component_borrows`]), then the fixed point
/// while the passes run over the members. Each `Env` has its own, so a
/// component a nested walk owns, on an `Env` of its own, starts with
/// none, and the outer component's stay for its remaining members.
#[derive(Default)]
pub(super) struct OwnTask {
    assume: std::sync::Mutex<HashMap<Node, u64>>,
    /// Whether the passes recheck a stored component ([`Recheck`]).
    recheck: std::sync::atomic::AtomicBool,
}

impl OwnTask {
    /// Whether the passes recheck a stored component: the counters,
    /// which report what a build had to own, leave them out.
    fn rechecks(&self) -> bool {
        self.recheck.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Member `node`'s assumed borrows, while its component is owned.
    fn assumed(&self, node: Node) -> Option<u64> {
        lock(&self.assume).get(&node).copied()
    }

    /// Sets each member's assumed borrows, the map before given back.
    fn assume(&self, borrows: HashMap<Node, u64>) -> HashMap<Node, u64> {
        std::mem::replace(&mut *lock(&self.assume), borrows)
    }

    /// Lowers member `node`'s assumed borrows to `m`.
    fn assume_member(&self, node: Node, m: u64) {
        lock(&self.assume).insert(node, m);
    }
}

/// The passes on a task recheck a stored component until dropped, panic
/// or not ([`OwnTask::rechecks`]).
struct Recheck<'t>(&'t OwnTask, bool);

impl<'t> Recheck<'t> {
    fn enter(task: &'t OwnTask) -> Self {
        Self(
            task,
            task.recheck
                .swap(true, std::sync::atomic::Ordering::Relaxed),
        )
    }
}

impl Drop for Recheck<'_> {
    fn drop(&mut self) {
        (self.0.recheck).store(self.1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A component is owned until dropped, panic or not: this thread's
/// `OWNING` is set and the task's assumptions from before are set aside,
/// then both are put back. Cost: two moves of the map.
pub(super) struct Owning<'t> {
    task: &'t OwnTask,
    outer: bool,
    assumed: HashMap<Node, u64>,
}

impl<'t> Owning<'t> {
    pub(super) fn enter(task: &'t OwnTask) -> Self {
        Self {
            task,
            outer: OWNING.replace(true),
            assumed: task.assume(HashMap::default()),
        }
    }
}

impl Drop for Owning<'_> {
    fn drop(&mut self) {
        OWNING.set(self.outer);
        self.task.assume(std::mem::take(&mut self.assumed));
    }
}

/// One thread's copies of answers the run memoizes behind a mutex, and
/// the run they are of (`Run::layout_key`): a warm read takes no lock, so
/// the threads that own components do not queue on the run's tables
/// (#2383). Each answer is fixed for the run once made, so a copy reads
/// what the table would. Cost: one entry per type or instance a thread
/// reads, in each map.
#[derive(Default)]
struct ThreadFacts {
    run: u64,
    /// `Run::own_types`. A type's facts never change once made, but its
    /// layout facts are added later, so a copy without them asks the
    /// table again.
    types: HashMap<Ty, TypeFacts>,
    /// `Run::drop_types` ([`Env::holds_drop_value`]).
    drops: HashMap<Ty, bool>,
    /// `Run::copy_types` (`OwnCx::copies`).
    copies: HashMap<Ty, Tri>,
    /// `Run::own_return_layouts` ([`Env::return_loan_layout`]).
    return_layouts: HashMap<Node, Option<u8>>,
}

/// Runs `f` over this thread's copies of run `run`'s facts, emptied
/// first when they are another run's.
fn thread_facts<R>(run: u64, f: impl FnOnce(&mut ThreadFacts) -> R) -> R {
    THREAD_FACTS.with_borrow_mut(|facts| {
        if facts.run != run {
            *facts = ThreadFacts {
                run,
                ..ThreadFacts::default()
            };
        }
        f(facts)
    })
}

/// One strongly connected component [`Run::owned_bottom_up`] owns: its
/// members in path order, whether it is recursive, and their inlined
/// bodies, taken by the thread that owns it.
type Component = std::sync::Mutex<Option<(Vec<Node>, bool, Inlined)>>;

/// Each walked node's inlined body and its hash, and in dev its store key
/// and the bodies its inlining read ([`Run::owned_bottom_up`]).
type Inlined = HashMap<Node, (walk::Form, Hash128, Option<(Hash128, Vec<DefId>)>)>;

/// [`Inlined`] with each body decoded, for the component's passes.
type Decoded = HashMap<Node, (Body, Hash128, Option<(Hash128, Vec<DefId>)>)>;

/// Type `t`'s facts, when this thread has read them in run `run`.
fn known_facts(run: u64, t: Ty) -> Option<TypeFacts> {
    thread_facts(run, |f| f.types.get(&t).copied())
}

/// Keeps a copy of type `t`'s facts in run `run` for this thread.
fn keep_facts(run: u64, t: Ty, entry: TypeFacts) {
    thread_facts(run, |f| f.types.insert(t, entry));
}

/// Records reads of `defs` for the innermost [`reading`] call running.
fn note_reads(defs: &[DefId]) {
    READS.with(|r| {
        if let Some(top) = r.borrow_mut().last_mut() {
            top.extend_from_slice(defs);
        }
    });
}

/// The bodies the innermost [`reading`] frame has read so far.
fn peek_reads() -> Vec<DefId> {
    READS.with(|r| r.borrow().last().cloned().unwrap_or_default())
}

/// Opens a [`reading`] frame, which [`close_reading`] closes.
fn open_reading() {
    READS.with(|r| r.borrow_mut().push(Vec::new()));
}

/// Closes the innermost [`open_reading`] frame: the bodies read in it.
fn close_reading() -> Vec<DefId> {
    READS.with(|r| r.borrow_mut().pop().unwrap_or_default())
}

/// Runs `f`, and returns the bodies it read through [`Run::lazy_body`].
/// A body's owned form read under another's reading would hold its reads
/// there; no dev build does, since only collection and release argument
/// promotion read one (`ProgramEnv::body`).
pub(super) fn reading<T>(f: impl FnOnce() -> T) -> (T, Vec<DefId>) {
    open_reading();
    let out = f();
    (out, close_reading())
}

impl hd_types::lookup::UnitContext for Run<'_> {
    fn get(&self, unit: usize) -> Option<&hd_types::lookup::UnitImpls> {
        self.unit_impls.get(unit)?;
        self.unit_impls(hd_base::UnitId::from_raw(u32::try_from(unit).ok()?))
    }
    fn units_at(
        &self,
        codes: [Option<u64>; 3],
    ) -> Box<dyn Iterator<Item = (usize, &hd_types::lookup::UnitImpls)> + '_> {
        let built = self.built_units.get_or_init(|| {
            (0..self.table.units.len())
                .map(super::u32_of)
                .filter(|&u| self.unit_impls(hd_base::UnitId::from_raw(u)).is_some())
                .collect()
        });
        Box::new(built.iter().filter_map(move |&u| {
            hd_types::work::view_slots(1);
            let table = self.unit_impls(hd_base::UnitId::from_raw(u))?;
            table
                .table
                .has_rows_at(codes)
                .then_some((u as usize, table))
        }))
    }
}

impl Run<'_> {
    /// The body table's entry for `def`.
    pub(super) fn lazy_body<'p>(&self, p: &'p ProgramTables, def: DefId) -> Option<&'p LazyBody> {
        note_reads(&[def]);
        p.body_entry(self.paths.hash(hd_base::PathId::from_raw(def.raw())), def)
    }

    /// Runs `f` with the passes' view of the program: every `Env` is built
    /// here. Its impls (`crates/hd_check/DESIGN.md` (trait solver) §3.2)
    /// are owner lookup over every unit, read from the run's own table,
    /// so no body pays for them: the built units' ids are listed once
    /// per run. A test program's `tests:` impls are its own table
    /// ([`ProgramTables::test_impls`]); a layout normalizes associated
    /// types through them.
    pub(super) fn with_env<T>(&self, p: &ProgramTables, f: impl FnOnce(&Env<'_>) -> T) -> T {
        let view = hd_types::lookup::ImplView {
            paths: &self.paths,
            owners: self.owners(),
            own: (!p.test_impls.def.is_empty()).then_some(&p.test_impls),
            units: self,
            universe: p.universe,
            extra: &p.extra,
            arity: &p.arity(),
            hidden: hd_types::lookup::Unseen::default(),
            plans: Some(self),
        };
        let task = OwnTask::default();
        f(&Env {
            run: self,
            p,
            impls: hd_types::solver::Impls::Owned(&view),
            sealed: self.known.sealed(),
            task: &task,
        })
    }

    /// Body `body`, with TIR hash `hash`, after the ownership passes, and
    /// its hash, which changes with them; `None`, with the error noted for
    /// `Collect`, when the passes refuse it or their output fails its
    /// verification.
    pub(super) fn own_body(
        &self,
        p: &ProgramTables,
        body: Body,
        hash: Hash128,
    ) -> Option<(Body, Hash128)> {
        let _work = OwnWork::enter();
        let owned = self.with_env(p, |env| {
            let mut body = body;
            // As in `Env::inlined_instance`: each layout once per run.
            let hash = hd_layout::cached_for_run(self.layout_key, || {
                let _span = super::phase("collect: inline");
                env.fold_and_inline(&mut body, TyList::EMPTY, hash)
            })?;
            if self.summaries.is_none() {
                return env.own_inlined(body, hash, TyList::EMPTY);
            }
            // Release: a component of its own (`reuse`).
            let n = (body.item, TyList::EMPTY);
            let mut bodies = Inlined::default();
            bodies.insert(n, (walk::Form::Body(Box::new(body)), hash, None));
            let key = self.component_key(env, &[n], false, &bodies);
            let hit = key.and_then(|key| self.stored_component(p, env, key, &[n]));
            // A build that rechecks its cache hits owns it again and
            // compares, as `Run::own_component` does.
            let hit = match hit {
                Some(hit) if !self.verifies_cache_hits() => {
                    let Some((_, body, hash, _)) = self.reuse_component(&[n], hit).pop() else {
                        return Err(NotImplemented::bug(
                            Stage::Collect,
                            "a stored component has no member",
                        ));
                    };
                    return Ok((body, hash));
                }
                hit => hit,
            };
            let _recheck = hit.as_ref().map(|_| Recheck::enter(env.task));
            let Some((walk::Form::Body(body), hash, _)) = bodies.remove(&n) else {
                return Err(NotImplemented::bug(
                    Stage::Collect,
                    "an inlined body left its table",
                ));
            };
            let mut owned = None;
            let inputs = key.and_then(|_| self.body_named_paths(&body));
            self.own_recorded(
                p,
                key,
                &[n],
                || inputs,
                |keep| {
                    let made = env.own_inlined(*body, hash, TyList::EMPTY);
                    if let Ok((body, hash)) = &made {
                        keep(n, body, *hash);
                    }
                    owned = Some(made);
                },
            );
            if let (Some(hit), Some(Ok((_, hash)))) = (&hit, &owned) {
                let owned = std::iter::once((n, *hash)).collect();
                self.recheck_component(p, &[n], hit, &owned);
            }
            owned.unwrap_or_else(|| {
                Err(NotImplemented::bug(
                    Stage::Collect,
                    "the passes did not run",
                ))
            })
        });
        match owned {
            Ok(owned) => Some(owned),
            Err(e) => {
                lock(&p.bodies.own_error).get_or_insert_with(|| e.to_string());
                None
            }
        }
    }

    /// Whether a node's owned form may have a key ([`Run::owned_key`]):
    /// release keys a component's instead (`reuse`), so its walk probes
    /// the store for none.
    fn keys_owned(&self) -> bool {
        self.summaries.is_none()
    }

    /// The store key of instance `n`'s owned form in a dev build, or
    /// `None` where a build may not share it: an item's own body's
    /// ([`Run::owned_std_key`], [`Run::package_owned_key`]), or a generic
    /// instance's ([`Run::instance_owned_key`]). An intrinsic's body
    /// collection writes has none (`Env::collection_writes`).
    fn owned_key(&self, env: &Env<'_>, n: Node) -> Option<Hash128> {
        if env.collection_writes(n.0) {
            return None;
        }
        if n.1 != TyList::EMPTY {
            let supplied = env.supplied_member(n).map(|(family, at)| (family.hash, at));
            return self.instance_owned_key(env.p, n, supplied);
        }
        let b = self.lazy_body(env.p, n.0)?;
        self.owned_std_key(n.0, b)
            .or_else(|| self.package_owned_key(n.0, b))
    }

    /// The store key of instance `n`'s owned form apart from whether the
    /// build may share it in dev: a std body's, a package body's or a
    /// generic instance's key ([`Run::owned_key`]). Release adds the
    /// inlined body's hash and the summaries the passes read (`reuse`).
    pub(super) fn unit_key(&self, env: &Env<'_>, n: Node) -> Option<Hash128> {
        if n.1 != TyList::EMPTY {
            let supplied = env.supplied_member(n).map(|(family, at)| (family.hash, at));
            return self.instance_key_any(env.p, n, supplied);
        }
        let b = self.lazy_body(env.p, n.0)?;
        self.std_key_any(n.0, b)
            .or_else(|| self.package_key_any(n.0, b))
    }

    /// The store key of std body `b`'s owned form (#1423), item `def`'s,
    /// or `None` where a build may not share it. One owned form serves
    /// every program, because each input of the passes is either in the
    /// key or the same in every program:
    /// - **Keyed**: the checked body (its TIR hash), std's declarations
    ///   and bodies the inliner copies (`toolchain` holds std's hash), the
    ///   pipeline (`const_fold`, `arg_promote` and every pass and knob),
    ///   the build profile, `checked` (`checked_room_calls`, the glue
    ///   items, the runtime) and whether the passes' output is verified.
    /// - **Program-wide queries, the same for a std body.** A std body
    ///   names only std's items and types built from std's constructors
    ///   and type parameters. So the `Env` queries the passes make are
    ///   about std declarations, layouts and impls, except where they scan
    ///   the program: impl selection, associated-type normalization and
    ///   `has_drop`. Implementation ownership (`trait.own.rule`,
    ///   `trait.own.orphan`) lets a package implement a trait only when it
    ///   owns the trait or the outer constructor of the target or of a
    ///   trait argument, and never a bare-parameter target through an
    ///   argument (`trait.own.bare-parameter`). Every one of those is
    ///   std's here, so no user impl can match, and selection at an open
    ///   type answers nothing (`Env::select_impl`).
    /// - **Left out**: a release build, whose passes read the callees'
    ///   summaries; a build whose root package is std, whose std is not
    ///   the toolchain's and may hold test impls; an entry root
    ///   (`OwnCx::entry_root`, the program's `main` or test cases). std is
    ///   never a fetched package (`Run::fetched`) or a host package.
    pub(super) fn owned_std_key(&self, def: DefId, b: &LazyBody) -> Option<Hash128> {
        if self.summarizes() {
            return None;
        }
        self.std_key_any(def, b)
    }

    /// [`Run::owned_std_key`] in any build: release keys the inlined body
    /// and the summaries read besides (`reuse`).
    fn std_key_any(&self, def: DefId, b: &LazyBody) -> Option<Hash128> {
        let (m, ..) = b.wire.as_ref()?;
        let std = self.table.packages.len() - 1;
        let entry_root = self
            .entry_roots
            .get()
            .is_some_and(|roots| roots.contains(&def));
        if self.package == "std" || usize::from(self.table.modules[*m].package) != std || entry_root
        {
            return None;
        }
        let mut k = StableHasher::new("owned-std-body-v3");
        k.hash(self.toolchain);
        k.hash(self.gates.key());
        k.hash(b.tir_hash()?);
        Some(k.finish())
    }

    /// The store key of package body `b`'s owned form, item `def`'s, or
    /// `None` where a build may not share it (#2028). The passes read the
    /// body, the program's declarations and impls, and the bodies the
    /// folds and the inliner copy in. The key holds the first; the entry
    /// holds the bodies read, each by path and TIR hash, and the
    /// declarations they and the body name, each by deep hash
    /// ([`Run::decl_rows`]), and [`Run::stored_owned`] takes it only
    /// while each still hashes the same (rustc's red-green check of a
    /// query's recorded reads). Keyed:
    /// - the settings in [`Run::owned_std_key`]'s key, and the root
    ///   package's key and settings ([`Run::hash_run_settings`]);
    /// - whether the body is an entry root (`OwnCx::entry_root`) and its
    ///   package fetched (`module.dbg.own-code`), and its TIR hash.
    ///
    /// Left out, as for std: a release build, whose passes read the
    /// callees' summaries, and a build that promotes arguments, which
    /// reads callees' owned bodies.
    pub(super) fn package_owned_key(&self, def: DefId, b: &LazyBody) -> Option<Hash128> {
        if self.summarizes() || self.gates.runs(Step::ArgPromote) {
            return None;
        }
        self.package_key_any(def, b)
    }

    /// [`Run::package_owned_key`] in any build ([`Run::std_key_any`]).
    fn package_key_any(&self, def: DefId, b: &LazyBody) -> Option<Hash128> {
        let (m, ..) = b.wire.as_ref()?;
        let package = usize::from(self.table.modules[*m].package);
        if package == self.table.packages.len() - 1 {
            return None;
        }
        let entry_root = self
            .entry_roots
            .get()
            .is_some_and(|roots| roots.contains(&def));
        let mut k = StableHasher::new("owned-package-body-v2");
        self.hash_run_settings(&mut k);
        k.hash(self.paths.hash(hd_base::PathId::from_raw(def.raw())));
        k.u8(u8::from(entry_root));
        k.u8(u8::from(self.fetched[package]));
        k.hash(b.tir_hash()?);
        self.hash_rendered(b, &mut k);
        Some(k.finish())
    }

    /// In a build that renders owned bodies (`Host::render_tir`, the
    /// fixture views), the hash of body `b`'s whole bytes, node indices
    /// included: the `own` view reads the owned form's node indices,
    /// which the TIR hash leaves out, so a stage case's body takes no
    /// owned form another case with the same path and code stored at
    /// other nodes. A build that renders nothing reads no node index of
    /// an owned form (emission reads only whether one is present), so a
    /// body moved in its file keeps its entry.
    fn hash_rendered(&self, b: &LazyBody, k: &mut StableHasher) {
        if !self.host.render_tir.is_empty()
            && let Some((_, entry, at)) = &b.wire
        {
            k.bytes(entry.get(at.clone()).unwrap_or_default());
        }
    }

    /// What every package body's, instance's and unit's key holds
    /// besides the unit itself: the settings in [`Run::owned_std_key`]'s
    /// key, and the root package's key and settings. The program's
    /// declarations are not in it: a stored unit's key holds those its
    /// emission names (`unit_decls`), and a stored owned form records
    /// those its passes could read ([`Run::decl_rows`]), so adding a
    /// function no body names keeps every entry (#3342).
    pub(super) fn hash_run_settings(&self, k: &mut StableHasher) {
        k.hash(self.toolchain);
        k.hash(self.gates.key());
        k.hash(self.package_key);
        k.hash(self.root_settings);
    }

    /// Like rustc's upstream monomorphizations, a std instance whose
    /// arguments are closed over std can be shared across programs.
    /// The orphan rule used by `std_key_any` now applies to the substituted
    /// body too. Check every nested owner, including closure captures,
    /// trait bindings and row keys. Open types retain the program key.
    ///
    /// Cost: iterative postorder on the interned type DAG. One expansion
    /// per distinct type and one lookup per edge, across the run.
    fn std_arguments(&self, args: TyList) -> bool {
        let pool = self.pool.types();
        let mut known = lock(&self.std_arguments);
        let mut pending = Vec::new();
        let mut children = Vec::new();
        for &arg in pool.list_items(args) {
            if !known.contains_key(&arg) {
                pending.push((arg, false));
            }
            while let Some((ty, expanded)) = pending.pop() {
                if known.contains_key(&ty) {
                    continue;
                }
                if !expanded {
                    let local = match pool.get(ty) {
                        TyData::Adt(AdtId::Declared(d), _)
                        | TyData::Closure { item: d, .. }
                        | TyData::Opaque { owner: d, .. } => self.is_std_def(d),
                        TyData::TraitValue { def, bindings, .. } => {
                            self.is_std_def(def)
                                && bindings.iter().all(|(id, _)| self.is_std_def(*id))
                        }
                        TyData::Fn { row, .. } | TyData::Row(row) | TyData::Context(row) => {
                            pool.row_data(row).params.is_empty()
                        }
                        TyData::Prim(_)
                        | TyData::Const(_)
                        | TyData::Never
                        | TyData::Ref { .. }
                        | TyData::Adt(..) => true,
                        TyData::Param(_)
                        | TyData::Assoc { .. }
                        | TyData::Poison
                        | TyData::Infer(_)
                        | TyData::Canon(_) => false,
                    };
                    if !local {
                        known.insert(ty, false);
                        continue;
                    }
                }
                children.clear();
                pool.children(ty, &mut children);
                if expanded || children.is_empty() {
                    let closed = children.iter().all(|t| known.get(t) == Some(&true));
                    known.insert(ty, closed);
                } else {
                    pending.push((ty, true));
                    pending.extend(children.iter().map(|&t| (t, false)));
                }
            }
            if known.get(&arg) != Some(&true) {
                return false;
            }
        }
        true
    }

    /// The store key of generic instance `(def, args)`'s owned form in a
    /// dev build, or `None` where a build may not share it (#2106):
    /// `H(settings, instance key, generic body TIR hash)`, where the
    /// instance key is `hd_mono::layout::instance_key` over each
    /// argument's `canon` (types by stable path, so the entry's recorded
    /// declarations, the arguments' among them, say what each path
    /// holds). The passes read the instance body, built from the generic
    /// body and the impls the arguments choose (the declarations), and
    /// the bodies the folds and the inliner copied into it: the entry
    /// holds those, as a package body's does ([`Run::store_owned`]), and
    /// a later build takes it only while each still hashes the same.
    ///
    /// Closed std instances use the same settings as `std_key_any`,
    /// plus the canonical arguments and definition. Otherwise the root
    /// package's key is in it, so a dependency's instance lives
    /// in its client's entries only, never in a build of the dependency
    /// (Swift's `@inlinable` client copy, `INSTANCE_TIR.md` at 421bcec83, decision 4).
    /// A compiler-supplied member's instance (`supplied`: its family's
    /// hash and its index there) runs a body generated for its target, the
    /// first argument: the generator is the toolchain's and reads the
    /// target's declarations, so the family's hash, the root body's wire
    /// hash, stands for the generic body. Left out, as for package
    /// bodies: a release build and a build that promotes arguments.
    ///
    /// Cost: the generic body's TIR hash once per run
    /// ([`LazyBody::tir_hash`]) and one `canon` digest per distinct type
    /// (`Run::own_canons`), so a key is linear in its arguments.
    pub(super) fn instance_owned_key(
        &self,
        p: &ProgramTables,
        (def, args): Node,
        supplied: Option<(Hash128, usize)>,
    ) -> Option<Hash128> {
        if self.summarizes() || self.gates.runs(Step::ArgPromote) {
            return None;
        }
        self.instance_key_any(p, (def, args), supplied)
    }

    /// [`Run::instance_owned_key`] in any build ([`Run::std_key_any`]).
    fn instance_key_any(
        &self,
        p: &ProgramTables,
        (def, args): Node,
        supplied: Option<(Hash128, usize)>,
    ) -> Option<Hash128> {
        if args == TyList::EMPTY {
            return None;
        }
        let std = if supplied.is_none() && !self.summarizes() && !self.gates.runs(Step::ArgPromote)
        {
            self.lazy_body(p, def)
                .and_then(|b| self.std_key_any(def, b))
                .filter(|_| self.std_arguments(args))
        } else {
            None
        };
        let mut k = if let Some(key) = std {
            let mut k = StableHasher::new("owned-std-instance-v1");
            k.hash(key);
            k
        } else {
            let mut k = StableHasher::new("owned-instance-v2");
            self.hash_run_settings(&mut k);
            k
        };
        if let Some((family, at)) = supplied {
            k.u8(1);
            k.hash(family);
            k.len(at);
        } else {
            let b = self.lazy_body(p, def)?;
            let (m, ..) = b.wire.as_ref()?;
            let package = usize::from(self.table.modules[*m].package);
            k.u8(0);
            k.u8(u8::from(
                self.fetched.get(package).copied().unwrap_or(false),
            ));
            k.hash(b.tir_hash()?);
            self.hash_rendered(b, &mut k);
        }
        let names = self.names();
        let args: Vec<_> = self
            .pool
            .list_items(args)
            .iter()
            .map(|&t| hd_mono::layout::KeyArg::Canon(t))
            .collect();
        let instance = hd_mono::layout::instance_key(
            &self.pool,
            &|d| names.path_hash(d),
            &mut lock(&self.own_canons),
            def,
            hd_mono::layout::Sub::Body(0),
            &args,
        );
        k.hash(instance);
        Some(k.finish())
    }

    /// The owned form stored under `key` ([`Run::owned_key`]), when every
    /// body its passes read still has the TIR hash they read.
    pub(super) fn stored_owned(
        &self,
        p: &ProgramTables,
        key: Hash128,
        args: TyList,
    ) -> Option<Stored> {
        let sections = self.lookup(hd_cache::EntryKind::Owned, key)?;
        self.owned_from(p, &sections, args)
    }

    /// The owned form an `owned` entry's sections hold, while the bodies
    /// it read are unchanged.
    fn owned_from(
        &self,
        p: &ProgramTables,
        sections: &[super::CacheSection],
        args: TyList,
    ) -> Option<Stored> {
        let [hash, wire, reads, decls, bodies] = sections else {
            return None;
        };
        for (path, then) in hash_rows(reads)? {
            if p.bodies.all.get(&path)?.tir_hash()? != then {
                return None;
            }
        }
        // A std body names no program declaration: no graph to build.
        if !decls.is_empty() && !self.decls(p).unchanged(hash_rows(decls)?) {
            return None;
        }
        for (path, then) in hash_rows(bodies)? {
            if self.body_decls(p, p.bodies.all.get(&path)?)? != then {
                return None;
            }
        }
        let hash = Hash128(u128::from_le_bytes((**hash).try_into().ok()?));
        let (body, names) = hd_tir::wire::read_body_knowing(
            wire,
            &self.pool,
            &self.paths,
            &self.syms,
            self.pool.list_items(args),
        )?;
        #[cfg(feature = "testing")]
        test_hooks::verify_wire(self, &body, args, wire);
        Some((body, hash, named(wire, &names, args)))
    }

    /// Stores node `n`'s owned form under `key`, with the bodies its
    /// passes read (`reads`) other than std's, which the toolchain hash
    /// covers, and its own, which the key holds: none for a std body.
    /// With them, the declarations those passes could read
    /// ([`Run::decl_rows`]), the form's own by deep hash and each body's
    /// by its digest, which a later build compares as it compares the
    /// bodies. Gives the stored bytes' [`Named`], `None` when nothing is
    /// stored.
    pub(super) fn store_owned(
        &self,
        p: &ProgramTables,
        n: Node,
        key: Hash128,
        (body, hash): &(Body, Hash128),
        mut reads: Vec<DefId>,
    ) -> Option<Named> {
        let def = n.0;
        let std = self.table.packages.len() - 1;
        reads.sort_stable_by_key(|d| d.raw());
        reads.dedup();
        let mut rows = Vec::with_capacity(reads.len() * 32);
        let mut sorted = Vec::with_capacity(reads.len());
        for &read in &reads {
            // A bodyless callee is a declaration, among the decls below.
            let Some(lazy) = self.lazy_body(p, read) else {
                continue;
            };
            let wire = lazy.wire.as_ref();
            if read == def
                || wire.is_some_and(|(m, ..)| usize::from(self.table.modules[*m].package) == std)
            {
                continue;
            }
            // A body built in this run has no bytes, and no later build
            // finds its zero hash.
            let then = lazy.tir_hash().unwrap_or_default();
            sorted.push((self.paths.hash(hd_base::PathId::from_raw(read.raw())), then));
        }
        // Path order, so equal reads give equal bytes in any run.
        sorted.sort_stable_by_key(|&(path, _)| path.0);
        for (path, then) in sorted {
            rows.extend_from_slice(&path.0.to_le_bytes());
            rows.extend_from_slice(&then.0.to_le_bytes());
        }
        // Ruled out: a refusal. The wire form maps every tag the passes
        // write, and `every_std_body_owned_form_round_trips` encodes each
        // std body's owned form.
        let (wire, names) = hd_tir::wire::write_body_knowing(
            body,
            &self.pool,
            &self.paths,
            &self.syms,
            self.pool.list_items(n.1),
        )
        .ok()?;
        let [decls, bodies] = self
            .decl_rows(p, &[n], &reads, &self.path_hashes(&names))?
            .sections();
        self.put(
            hd_cache::EntryKind::Owned,
            key,
            &[&hash.0.to_le_bytes(), &wire, &rows, &decls, &bodies],
        );
        Some(named(&wire, &names, n.1))
    }

    /// The stable hashes of the paths inlined body `form` names: its
    /// stored bytes' tables, or those its encoding writes. `None` when it
    /// has no wire form.
    fn inlined_paths(&self, form: &walk::Form) -> Option<Vec<Hash128>> {
        match form {
            walk::Form::Stored(wire) => hd_tir::wire::body_path_hashes(wire),
            walk::Form::Body(body) => self.body_named_paths(body),
        }
    }

    /// The stable hashes of the paths `body`'s encoding names.
    fn body_named_paths(&self, body: &Body) -> Option<Vec<Hash128>> {
        hd_tir::wire::write_body_named(body, &self.pool, &self.paths, &self.syms)
            .ok()
            .map(|(_, paths)| self.path_hashes(&paths))
    }

    /// Each path's stable hash.
    pub(super) fn path_hashes(&self, paths: &[hd_base::PathId]) -> Vec<Hash128> {
        paths.iter().map(|&p| self.paths.hash(p)).collect()
    }

    /// The declarations the passes that made node `n`'s owned form could
    /// read (#3342), in two parts. `decls`: each declaration the form
    /// itself names (`out`, its wire form's paths) or its type arguments
    /// reach, by path hash and deep hash ([`unit_decls::Decls::rows`]).
    /// `bodies`: each non-std checked body the form was made from, its
    /// node's and every body the inliner and the folds read (`reads`),
    /// by path hash and [`Run::body_decls`], the digest of the
    /// declarations its tables name. A declaration's deep hash covers
    /// what it reaches: its signature's types, their fields, and each
    /// impl that names it or them, so impl selection, `has_drop`, layouts
    /// and inferred rows read nothing outside them. `None` when a
    /// declaration has no wire form.
    ///
    /// A body read stands as one row, not as one per path its tables
    /// hold: either goes stale on the same edits, and a lifted generic
    /// local function's instance, whose node is its item's, would
    /// otherwise copy the item's every path into each instance's record,
    /// quadratic in a body of n instances (the scale check's
    /// `generic-local-fns`). rustc's dependency graph does the same: a
    /// query's record holds the fingerprint of each query it read, not
    /// that query's own inputs. Cost: one probe per path `out` names and
    /// per ancestor of a type argument's declaration, and one row per
    /// body, whose digest is made once per run.
    pub(super) fn decl_rows(
        &self,
        p: &ProgramTables,
        nodes: &[Node],
        reads: &[DefId],
        out: &[Hash128],
    ) -> Option<DeclRows> {
        let mut tys = Vec::new();
        for &(_, args) in nodes {
            tys.extend_from_slice(self.pool.list_items(args));
        }
        let decls = self
            .decls(p)
            .rows(&self.names(), out.iter().copied(), &tys)?;
        let mut bodies = Vec::new();
        for &d in nodes.iter().map(|(d, _)| d).chain(reads) {
            // A std body names only std's declarations, which the
            // toolchain hash covers, but in a build of std itself.
            if self.package != "std" && self.is_std_def(d) {
                continue;
            }
            let path = self.paths.hash(hd_base::PathId::from_raw(d.raw()));
            // A bodyless callee is a declaration, and a body built in this
            // run has no bytes for a later build to find.
            let Some(lazy) = p.bodies.all.get(&path).filter(|b| b.wire.is_some()) else {
                continue;
            };
            bodies.push((path, self.body_decls(p, lazy)?));
        }
        bodies.sort_stable_by_key(|&(path, _)| path.0);
        bodies.dedup();
        Some(DeclRows { decls, bodies })
    }

    /// The digest of the declarations checked body `lazy`'s stored tables
    /// name, each by its deep hash ([`unit_decls::Decls::rows`]), once per
    /// run: what a [`DeclRows`] body row records and a later build
    /// compares. `None` when the body has no bytes or a declaration it
    /// names has no wire form. Cost: one hash per path row of its tables
    /// and one probe per path, on its first ask.
    pub(super) fn body_decls(&self, p: &ProgramTables, lazy: &LazyBody) -> Option<Hash128> {
        *lazy.decls.get_or_init(|| {
            let (_, entry, at) = lazy.wire.as_ref()?;
            let paths = hd_tir::wire::body_path_hashes(entry.get(at.clone())?)?;
            let rows = self.decls(p).rows(&self.names(), paths, &[])?;
            let mut k = StableHasher::new("body-declarations-v1");
            k.len(rows.len());
            for (path, deep) in rows {
                k.hash(path);
                k.hash(deep);
            }
            Some(k.finish())
        })
    }

    /// Node `n`'s store probe for [`Run::owned_bottom_up`], or `None` when
    /// the walk will not look it up: it is owned, or past the depth limit.
    /// It reads and decodes the stored owned form and counts nothing; the
    /// walk counts the lookup when it takes the probe. Each probe is
    /// independent of the walk's order: the key and the entry are
    /// functions of the node and the unchanged bodies.
    fn probe_owned(&self, env: &Env<'_>, n: Node) -> Option<OwnedProbe> {
        lock(&self.counters).owned_probes += 1;
        let owned = if n.1 == TyList::EMPTY {
            self.lazy_body(env.p, n.0)
                .is_none_or(|b| b.owned.get().is_some())
        } else {
            lock(&self.instances).contains_key(&n)
        };
        if owned || deep(&self.pool, &mut lock(&env.p.probes).depths, n) {
            return None;
        }
        let Some(key) = self.owned_key(env, n) else {
            return Some(OwnedProbe {
                key: None,
                hit: None,
                stored: None,
            });
        };
        let sections = self.fetch(hd_cache::EntryKind::Owned, key);
        Some(OwnedProbe {
            key: Some(key),
            hit: Some(sections.is_some()),
            stored: sections.and_then(|s| self.owned_from(env.p, &s, n.1)),
        })
    }

    /// Decodes the bodies `body` calls by item, on the task's threads, before
    /// [`Env::summarized_callees`] reads each one's kind
    /// (`ProgramEnv::generics_owner`): the same decodes, each memoized,
    /// made at once instead of one after another.
    fn decode_callees(&self, p: &ProgramTables, body: &Body) {
        let mut seen = hd_base::HashSet::default();
        let defs: Vec<DefId> = (0..body.len())
            .filter(|&i| body.tags[i] == Tag::Call)
            .filter_map(|i| match body.callee(i)? {
                Callee::Item { def, .. } => Some(def),
                Callee::TraitMethod { .. } => None,
            })
            .filter(|&def| seen.insert(def))
            .filter(|&def| {
                self.lazy_body(p, def)
                    .is_some_and(|b| b.body.get().is_none())
            })
            .collect();
        if defs.len() >= PROBE_BATCH {
            hd_sched::par_map(&defs, |&def| {
                if let Some(b) = self.lazy_body(p, def) {
                    self.decode(b);
                }
            });
        }
    }

    /// In dev without argument promotion, ownership reads neither summaries
    /// nor callees' owned forms. Even recursive members are independent.
    /// Like rustc's parallel mono-item collection, visit each instance
    /// once, here in batches of newly discovered callees. Keep the passes
    /// for one final batch so a long body cannot stall discovery.
    ///
    /// Cost: O(nodes + call edges) scheduling per walk, with one visited
    /// set and one pending body per miss. A batch contains only previously
    /// unseen nodes, so at most one round per node on a chain. No SCCs,
    /// reverse edges, path sorting or depth levels (#3351).
    fn own_independent(&self, p: &ProgramTables, root: Node) {
        let mut seen = hd_base::HashSet::default();
        let mut batch = vec![root];
        seen.insert(root);
        lock(&p.probes).seen.insert(root);
        let mut pending = Vec::new();
        while !batch.is_empty() {
            let serial = batch.len() == 1;
            let prepare = |&n: &Node| {
                let _work = OwnWork::enter();
                self.with_env(p, |env| {
                    let probe = lock(&p.probes).made.remove(&n);
                    let probe = probe.or_else(|| {
                        if serial {
                            lock(&self.counters).owned_serial_probes += 1;
                        }
                        self.probe_owned(env, n)
                    })?;
                    if let Some(hit) = probe.hit {
                        self.count_lookup(hd_cache::EntryKind::Owned, hit);
                    }
                    if let Some(stored) = probe.stored {
                        let calls = env.summarized_callees(&stored.0);
                        return Some((calls, Some(stored), None));
                    }
                    let (made, reads) = reading(|| env.inlined_instance(n));
                    let Ok(Some((body, hash))) = made else {
                        return Some((env.borrowed_effect_callees(n), None, None));
                    };
                    let calls = env.summarized_callees(&body);
                    let mut bodies = Inlined::default();
                    let store = probe.key.map(|key| (key, reads));
                    bodies.insert(n, (walk::Form::Body(Box::new(body)), hash, store));
                    let component = std::sync::Mutex::new(Some((vec![n], false, bodies)));
                    Some((calls, None, Some(component)))
                })
            };
            let got = if serial {
                vec![prepare(&batch[0])]
            } else {
                hd_sched::par_map(&batch, prepare)
            };
            let before = pending.len();
            let mut next = Vec::new();
            let mut hits = Vec::new();
            for (n, result) in batch.into_iter().zip(got) {
                let Some((calls, stored, component)) = result else {
                    continue;
                };
                if let Some(stored) = stored {
                    self.take_stored(p, n, stored);
                    hits.extend(calls);
                } else {
                    next.extend(calls.into_iter().filter(|&c| seen.insert(c)));
                    pending.extend(component);
                }
            }
            if !serial {
                lock(&self.counters).batched_inlines += pending.len() - before;
            }
            if !next.is_empty() {
                lock(&p.probes).seen.extend(next.iter().copied());
            }
            // Cache hits stop this walk. Prefetch their callees for later
            // roots, excluding everything already scheduled here.
            if !hits.is_empty() {
                self.probe_callees(p, &hits);
            }
            batch = next;
        }
        let own = |c: &Component| self.with_env(p, |env| self.own_component(p, env, c));
        if pending.len() < 2 {
            for c in &pending {
                own(c);
            }
        } else {
            hd_sched::par_map(&pending, own);
        }
    }

    /// Owns the instances `root` reaches through the callee scan.
    /// Independent dev bodies use a worklist. Other walks process
    /// strongly connected components in callee-first order.
    /// Release records each body's summary (`crates/hd_opt/DESIGN.md` §9,
    /// "Where they are computed"), which its callers' passes read. Dev
    /// records none, and takes a body from the store while its key
    /// ([`Run::owned_key`]) and the bodies it read are unchanged, neither
    /// inlined nor owned nor walked through; it stores each body it owns,
    /// with those reads (#2106).
    ///
    /// Each instance's body is its item's own, or a generic item's at its
    /// type arguments ([`Env::inlined_instance`]), and the passes run over
    /// it once: an item's own body is its lazy body's owned entry, a
    /// generic instance's is kept for collection (`Run::instances`). Each
    /// component's members are owned in path order and marked when it is
    /// recursive. A body the walk leaves unowned is owned again by
    /// `Run::body_of` or `Env::owned_instance`, which report a refusal.
    ///
    /// The probes outlive the walk ([`Probes`]): collection asks for each
    /// body by its own call, and a body taken from the store ends its walk
    /// at once, so the callees of a stored body are probed when it is
    /// taken, for the walks collection starts next.
    /// Cost: one store probe per dev node, and one lock per level's
    /// component.
    pub(super) fn owned_bottom_up(&self, p: &ProgramTables, root: Node) {
        let owned = |n: Node| {
            if n.1 == TyList::EMPTY {
                self.lazy_body(p, n.0)
                    .is_none_or(|b| b.owned.get().is_some())
            } else {
                lock(&self.instances).contains_key(&n)
            }
        };
        if owned(root) {
            return;
        }
        let _span = super::phase("collect: own bottom-up");
        let _work = OwnWork::enter();
        // A nested walk stays on its thread ([`OWNING`]), and its probes
        // would record their reads on other threads than the reading
        // that wants them ([`reading`]).
        let nested = OWNING.get() || READS.with_borrow(|r| !r.is_empty());
        if !nested && self.keys_owned() && !self.gates.runs(Step::ArgPromote) {
            self.own_independent(p, root);
            return;
        }
        self.with_env(p, |env| {
            let keys = RefCell::new(HashMap::<Node, Hash128>::default());
            let done = |n: Node| {
                // A nested walk takes no probe: the reads it records are
                // the ones its own thread makes.
                let probe = {
                    let mut probes = lock(&p.probes);
                    probes.seen.insert(n);
                    (!nested).then(|| probes.made.remove(&n)).flatten()
                };
                if owned(n) || deep(&self.pool, &mut lock(&p.probes).depths, n) {
                    return true;
                }
                // A probe's lookup counts here, where a serial walk makes it.
                let (key, stored) = if let Some(OwnedProbe { key, hit, stored }) = probe {
                    if let Some(hit) = hit {
                        self.count_lookup(hd_cache::EntryKind::Owned, hit);
                    }
                    (key, stored)
                } else {
                    if !self.keys_owned() {
                        return false;
                    }
                    let mut counters = lock(&self.counters);
                    counters.owned_probes += 1;
                    counters.owned_serial_probes += 1;
                    drop(counters);
                    let key = self.owned_key(env, n);
                    (key, key.and_then(|key| self.stored_owned(p, key, n.1)))
                };
                let Some(key) = key else {
                    return false;
                };
                let Some(stored) = stored else {
                    keys.borrow_mut().insert(n, key);
                    return false;
                };
                if !nested {
                    self.decode_callees(p, &stored.0);
                    self.probe_callees(p, &env.summarized_callees(&stored.0));
                }
                self.take_stored(p, n, stored);
                true
            };
            let inlined = RefCell::new(Inlined::default());
            // Each entered node's callees, for its component's level.
            let edges = RefCell::new(HashMap::<Node, Vec<Node>>::default());
            // Each inlined node's memory equation, for its component.
            let equations =
                RefCell::new(HashMap::<Node, hd_tir::own::memory_effects::BodyEffects>::default());
            let mut callees = |n: Node| {
                let key = keys.borrow().get(&n).copied();
                let facts_of = |body: &Body| {
                    if !nested {
                        self.decode_callees(p, body);
                    }
                    walk::Facts {
                        callees: env.summarized_callees(body),
                        equation: (self.summaries.is_some())
                            .then(|| env.conditional_equation(body)),
                    }
                };
                // A refused body stays unowned: `owned_instance` reports it.
                let (walked, read) = if key.is_some() {
                    let (made, read) = reading(|| env.inlined_instance(n));
                    let walked = made.map(|made| {
                        made.map(|(body, hash)| {
                            let facts = facts_of(&body);
                            (walk::Form::Body(Box::new(body)), hash, facts)
                        })
                    });
                    (walked, read)
                } else {
                    let inline = || env.inlined_instance(n);
                    (
                        self.inline_recorded(p, env, n, inline, facts_of),
                        Vec::new(),
                    )
                };
                let out = if let Ok(Some((form, hash, facts))) = walked {
                    let store = key.map(|key| (key, read));
                    inlined.borrow_mut().insert(n, (form, hash, store));
                    if let Some(equation) = facts.equation {
                        equations.borrow_mut().insert(n, equation);
                    }
                    facts.callees
                } else {
                    env.borrowed_effect_callees(n)
                };
                if !nested {
                    self.probe_callees(p, &out);
                }
                edges.borrow_mut().insert(n, out.clone());
                out
            };
            // The components to own, by level: a component's level is one
            // above its highest callee component's in this walk, so the
            // components of one level call none of each other's members.
            let mut levels: Vec<Vec<Component>> = Vec::new();
            let mut level_of: HashMap<Node, usize> = HashMap::default();
            let names = self.names();
            let mut canons = hd_mono::layout::CanonMemo::default();
            // A member's path, then one digest of its type arguments.
            let mut order = |n: &Node| {
                let mut args = StableHasher::new("instance-order-v1");
                for &t in self.pool.list_items(n.1) {
                    args.hash(hd_mono::layout::canon(
                        &self.pool,
                        &|d| names.path_hash(d),
                        &mut canons,
                        t,
                    ));
                }
                (names.path(n.0), args.finish())
            };
            let mut own = |members: &mut Vec<Node>, recursive: bool| {
                members.sort_stable_by_cached_key(&mut order);
                let indices: HashMap<_, _> = members
                    .iter()
                    .copied()
                    .enumerate()
                    .map(|(i, n)| (n, i))
                    .collect();
                if let Some(all) = &self.summaries {
                    // Complete write effects are monotone. A reverse-edge
                    // worklist transfers each parameter, handle and shape
                    // bit/external once per call, rather than rechecking
                    // every body after every callee change.
                    use hd_tir::own::memory_effects::{Call, Equation, Writes};
                    let mut made = equations.borrow_mut();
                    let equations: Vec<_> = members
                        .iter()
                        .map(|member| {
                            let effects = if let Some(effects) = made.remove(member) {
                                effects
                            } else {
                                env.borrowed_equation(*member).unwrap_or_else(|| {
                                    hd_tir::own::memory_effects::BodyEffects {
                                        direct: Writes::EXTERNAL,
                                        calls: Vec::new(),
                                    }
                                })
                            };
                            let mut equation = Equation {
                                direct: effects.direct,
                                calls: Vec::new(),
                            };
                            for call in effects.calls {
                                let target = env.callee_node(&call.callee);
                                if target.is_some_and(|node| ProgramEnv::suspends(env, node.0)) {
                                    equation.direct.join(call.transfer.apply(Writes::EXTERNAL));
                                } else if let Some(callee) =
                                    target.and_then(|n| indices.get(&n).copied())
                                {
                                    equation.calls.push(Call {
                                        callee,
                                        transfer: call.transfer,
                                    });
                                } else {
                                    equation
                                        .direct
                                        .join(call.transfer.apply(env.call_writes(&call.callee)));
                                }
                            }
                            equation
                        })
                        .collect();
                    let effects = hd_tir::own::memory_effects::solve(&equations);
                    for (&member, effects) in members.iter().zip(effects) {
                        self.register(member);
                        all.recorded.set_memory(member, effects);
                    }
                    if recursive {
                        for &m in members.iter() {
                            lock(&all.cycle).insert(m, members[0]);
                        }
                    }
                }
                let edges = edges.borrow();
                let level = members
                    .iter()
                    .flat_map(|m| edges.get(m).into_iter().flatten())
                    .filter(|c| !indices.contains_key(*c))
                    .filter_map(|c| level_of.get(c))
                    .map(|&l| l + 1)
                    .max()
                    .unwrap_or(0);
                let mut inlined = inlined.borrow_mut();
                let bodies = members
                    .iter()
                    .filter_map(|m| Some((*m, inlined.remove(m)?)))
                    .collect();
                for &m in members.iter() {
                    level_of.insert(m, level);
                }
                if levels.len() <= level {
                    levels.resize_with(level + 1, Vec::new);
                }
                levels[level].push(std::sync::Mutex::new(Some((
                    std::mem::take(members),
                    recursive,
                    bodies,
                ))));
            };
            hd_opt::inline::bottom_up(root, &done, &mut callees, &mut own);
            // The passes over a component read only its callees' summaries
            // and its own members' assumptions, so one level's components
            // run on the task's threads (LLVM's CGSCC order, a level at a
            // time). Each writes only its members' entries, so the result
            // is the same at any thread count. A nested walk stays on its
            // thread ([`OWNING`]). Dev passes read neither summaries nor,
            // without argument promotion, a callee's owned body: all its
            // components are one level.
            if !self.summarizes() && !self.gates.runs(Step::ArgPromote) {
                levels = vec![levels.into_iter().flatten().collect()];
            }
            for level in &levels {
                if nested || level.len() == 1 {
                    for c in level {
                        self.own_component(p, env, c);
                    }
                } else {
                    hd_sched::par_map(level, |c| {
                        self.with_env(p, |env| self.own_component(p, env, c));
                    });
                }
            }
        });
    }

    /// Probes the store for each of `callees` that no walk has probed or
    /// entered, all at once on the task's threads (a level of rustc's
    /// parallel query prefetch): the probes are the walks' serial cost.
    /// A probe that finds the stored owned form finishes that callee's
    /// walk here, as [`Run::owned_bottom_up`] would take it, and its own
    /// callees are probed next, a level at a time; a body taken from the
    /// store ends its walk at once, so without this collection walked a
    /// stored body's callees one after another (#2637). Other probes wait
    /// for the walk that enters their node ([`Probes`]). Fewer than
    /// [`PROBE_BATCH`] fresh callees are left to the walk, one after
    /// another.
    /// cost: one probe per fresh callee, on the task's threads, and one
    /// store of each hit's owned form on this thread.
    fn probe_callees(&self, p: &ProgramTables, callees: &[Node]) {
        if !self.keys_owned() {
            return;
        }
        let mut fresh = fresh_callees(p, callees);
        while fresh.len() >= PROBE_BATCH {
            let got = hd_sched::par_map(&fresh, |&c| {
                let _work = OwnWork::enter();
                self.with_env(p, |env| {
                    let probe = self.probe_owned(env, c)?;
                    let next = probe
                        .stored
                        .as_ref()
                        .map(|(body, ..)| env.summarized_callees(body));
                    Some((probe, next))
                })
            });
            let mut next = Vec::new();
            for (c, got) in fresh.into_iter().zip(got) {
                match got {
                    Some((
                        OwnedProbe {
                            hit: Some(hit),
                            stored: Some(stored),
                            ..
                        },
                        Some(callees),
                    )) => {
                        self.count_lookup(hd_cache::EntryKind::Owned, hit);
                        self.take_stored(p, c, stored);
                        next.extend(callees);
                    }
                    Some((probe, _)) => {
                        lock(&p.probes).made.insert(c, probe);
                    }
                    None => {}
                }
            }
            fresh = fresh_callees(p, &next);
        }
    }

    /// Keeps node `n`'s owned form, taken from the store: an instance's
    /// for collection, an item's own in its lazy body.
    fn take_stored(&self, p: &ProgramTables, n: Node, (body, hash, named): Stored) {
        #[cfg(feature = "testing")]
        let armed = test_hooks::verify_stored(self, p, &body);
        #[cfg(not(feature = "testing"))]
        let armed = false;
        // A verifying build holds a stored body to the verifier its cold
        // build passed, so a store or wire fault fails it as a cold one
        // would (#2861); `Collect` fails with the first finding.
        let verify = self.verifies_cache_hits() || (self.verifies_own() && !self.is_std_def(n.0));
        if armed || verify {
            let errs = self.with_env(p, |env| hd_tir::ir::verify_owned(&body, env));
            let path = self.names().path(body.item);
            if let Some(text) = finding(&path, "the stored form", &errs) {
                lock(&p.bodies.own_error).get_or_insert(text);
            }
            lock(&self.counters).stored_verified += 1;
        }
        if n.1 != TyList::EMPTY {
            let body = std::sync::Arc::new(body);
            keep_wire(p, &body, Some(&body), named);
            lock(&self.instances).insert(n, Some(body));
        } else if let Some(lazy) = self.lazy_body(p, n.0)
            && lazy.owned.set(Some((body, hash))).is_ok()
            && let Some(Some((body, _))) = lazy.owned.get()
        {
            keep_wire(p, body, None, named);
        }
    }

    /// Owns component `c` of [`Run::owned_bottom_up`] on this thread: a
    /// recursive one's borrows first ([`Env::component_borrows`]), then the
    /// passes over each member in path order; in dev each owned member is
    /// stored with the bodies its inlining and its passes read.
    fn own_component(&self, p: &ProgramTables, env: &Env<'_>, c: &Component) {
        let Some((members, recursive, bodies)) = lock(c).take() else {
            return;
        };
        let _owning = Owning::enter(env.task);
        let _work = OwnWork::enter();
        // Release: the component from the store while every summary its
        // passes read answers the same (`reuse`).
        let key = (self.summaries.as_ref())
            .and_then(|_| self.component_key(env, &members, recursive, &bodies));
        let hit = key.and_then(|key| self.stored_component(p, env, key, &members));
        // A build that rechecks its cache hits runs the passes on a hit
        // too, uncounted, and compares what they write with the entry
        // (rustc's `-Z incremental-verify-ich`): a read the passes made
        // that the record misses fails it (#3303).
        let hit = match hit {
            Some(hit) if !self.verifies_cache_hits() => {
                for (m, body, hash, named) in self.reuse_component(&members, hit) {
                    self.keep_owned(p, m, body, hash, named);
                }
                return;
            }
            hit => hit,
        };
        let _recheck = hit.as_ref().map(|_| Recheck::enter(env.task));
        let mut owned_hashes = HashMap::default();
        // What the inlined bodies name, for the record (`reuse`).
        let inputs = key.and_then(|_| {
            let mut all = Vec::new();
            for (form, ..) in bodies.values() {
                all.extend(self.inlined_paths(form)?);
            }
            Some(all)
        });
        // The passes run: each stored inlined body is decoded now.
        let mut bodies: Decoded = bodies
            .into_iter()
            .filter_map(|(m, (form, hash, store))| {
                let body = match form {
                    walk::Form::Body(body) => *body,
                    walk::Form::Stored(wire) => self
                        .decoded(m, &wire, hit.is_none())
                        .or_else(|| env.inlined_instance(m).ok().flatten().map(|(body, _)| body))?,
                };
                Some((m, (body, hash, store)))
            })
            .collect();
        self.own_recorded(
            p,
            key,
            &members,
            || inputs,
            |keep| {
                if recursive {
                    let borrows = env.component_borrows(&members, &bodies);
                    env.task.assume(borrows);
                }
                for &m in &members {
                    let (owned, named) = match bodies.remove(&m) {
                        Some((body, hash, Some((key, mut read)))) => {
                            let (owned, passes) = reading(|| env.own_inlined(body, hash, m.1).ok());
                            let named = owned.as_ref().and_then(|owned| {
                                read.extend(passes);
                                self.store_owned(p, m, key, owned, read)
                            });
                            (owned, named)
                        }
                        Some((body, hash, None)) => (env.own_inlined(body, hash, m.1).ok(), None),
                        None => (None, None),
                    };
                    if let Some((body, hash)) = &owned {
                        keep(m, body, *hash);
                        owned_hashes.insert(m, *hash);
                    }
                    if m.1 != TyList::EMPTY {
                        let owned = owned.map(|(body, _)| std::sync::Arc::new(body));
                        if let (Some(body), Some(named)) = (&owned, named) {
                            keep_wire(p, body, Some(body), named);
                        }
                        lock(&self.instances).insert(m, owned);
                    } else if let (Some(lazy), Some(owned)) = (self.lazy_body(p, m.0), owned)
                        && lazy.owned.set(Some(owned)).is_ok()
                        && let (Some(Some((body, _))), Some(named)) = (lazy.owned.get(), named)
                    {
                        keep_wire(p, body, None, named);
                    }
                }
            },
        );
        if let Some(hit) = &hit {
            self.recheck_component(p, &members, hit, &owned_hashes);
        }
    }
}

/// A program's dev store probes ([`Run::probe_callees`]): the nodes
/// probed or walked, so none is probed twice, and the probes no walk has
/// taken yet. Each probe is a function of its node and the unchanged
/// bodies, so any later walk may take it.
#[derive(Default)]
pub(super) struct Probes {
    seen: hd_base::HashSet<Node>,
    made: HashMap<Node, OwnedProbe>,
    /// Each type's argument depth ([`deep`]), for every walk and probe of
    /// the program: a memo per walk or probe walked each nested type
    /// again, so a program nesting generic instances k deep did O(k^2).
    depths: HashMap<Ty, u32>,
}

/// A node's store probe ([`Run::probe_owned`]): its owned key, whether
/// its lookup hit (none without a key), and the stored owned form while
/// the bodies it read are unchanged.
struct OwnedProbe {
    key: Option<Hash128>,
    hit: Option<bool>,
    stored: Option<Stored>,
}

/// A stored owned form: the body, its hash, and its bytes' [`Named`].
/// A verifier's first finding of `errs` in the body at `path`, the form
/// `what` names, as an internal error's text; `None` without one.
fn finding(path: &str, what: &str, errs: &[hd_tir::ir::VerifyError]) -> Option<String> {
    let e = errs.first()?;
    Some(format!(
        "{what} for `{path}` fails invariant {} at %{}: {} ({} findings)",
        e.invariant,
        e.inst,
        e.what,
        errs.len()
    ))
}

pub(super) type Stored = (Body, Hash128, Named);

/// An owned form's wire content hash (`hd_tir::wire::content_hash`) and
/// the declarations its tables name, from the bytes the store holds or
/// was just given: a dev link's unit key reads them ([`Wire`]) instead of
/// encoding the body again.
/// The final field records which types the key supplies for the debug
/// re-encoding check. Reach and unit keys include the instance identity.
pub(super) type Named = (Hash128, Box<[DefId]>, TyList);

/// The declarations an owned form's passes could read ([`Run::decl_rows`]):
/// those it names by deep hash, and the bodies it was made from by the
/// digest of the declarations each names ([`Run::body_decls`]).
pub(super) struct DeclRows {
    pub(super) decls: Vec<(Hash128, Hash128)>,
    pub(super) bodies: Vec<(Hash128, Hash128)>,
}

impl DeclRows {
    /// The rows as two sections of 32-byte rows, for an `owned` entry.
    fn sections(&self) -> [Vec<u8>; 2] {
        let bytes = |rows: &[(Hash128, Hash128)]| -> Vec<u8> {
            (rows.iter())
                .flat_map(|(path, then)| [path.0.to_le_bytes(), then.0.to_le_bytes()])
                .flatten()
                .collect()
        };
        [bytes(&self.decls), bytes(&self.bodies)]
    }
}

/// [`Named`] of an owned form's bytes `wire`, whose tables name `paths`.
/// The 32-byte rows of a stored section, each two hashes: a path and
/// what it had; `None` when the section is not whole rows.
fn hash_rows(section: &[u8]) -> Option<impl Iterator<Item = (Hash128, Hash128)> + '_> {
    let (rows, rest) = section.as_chunks::<32>();
    rest.is_empty().then(|| {
        rows.iter().map(|row| {
            let (a, b) = row.split_at(16);
            let half = |h: &[u8]| Hash128(u128::from_le_bytes(h.try_into().unwrap_or([0; 16])));
            (half(a), half(b))
        })
    })
}

fn named(wire: &[u8], paths: &[hd_base::PathId], args: TyList) -> Named {
    let defs = paths.iter().map(|p| DefId::from_raw(p.raw())).collect();
    (hd_tir::wire::content_hash(wire), defs, args)
}

/// The [`Named`] of a body the run keeps, by its address
/// (`ProgramTables::wires`). An instance's entry holds its body, so no
/// later body takes the address; an item's lives in its lazy body, as
/// long as the tables.
pub(super) struct Wire {
    pub(super) named: Named,
    _keep: Option<std::sync::Arc<Body>>,
}

/// Keeps `named` for `body`, now placed where the run keeps it; `keep` is
/// an instance's shared body.
pub(super) fn keep_wire(
    p: &ProgramTables,
    body: &Body,
    keep: Option<&std::sync::Arc<Body>>,
    named: Named,
) {
    let wire = Wire {
        named,
        _keep: keep.cloned(),
    };
    let at = std::ptr::from_ref(body).addr();
    p.wires.write(at as u64).insert(at, wire);
}

/// The nodes of `callees` no walk or probe has seen yet, now marked.
fn fresh_callees(p: &ProgramTables, callees: &[Node]) -> Vec<Node> {
    let seen = &mut lock(&p.probes).seen;
    callees
        .iter()
        .copied()
        .filter(|&c| seen.insert(c))
        .collect()
}

/// The fewest fresh callees a walk probes on the task's threads. A probe
/// is a store read and a body decode, about 10 µs; a map's round trip
/// through the pool costs about one probe, so fewer run in order.
const PROBE_BATCH: usize = 4;

/// Whether instance `n` is past collection's type-argument depth limit:
/// collection stops there before it asks for the body, so the walk does
/// not enter one, as polymorphic recursion would grow without end.
fn deep(pool: &InternPool, depths: &mut HashMap<Ty, u32>, n: Node) -> bool {
    pool.list_items(n.1).iter().any(|&t| {
        hd_mono::type_argument_depth(pool, depths, t) > u32::from(hd_mono::layout::MAX_DEPTH)
    })
}

#[cfg(feature = "testing")]
pub(crate) mod test_hooks;

impl CleanupEnv for Env<'_> {
    fn returns_guard(&self, def: DefId) -> bool {
        use hd_tir::ir::loan_word;
        let Some(lazy) = self.run.lazy_body(self.p, def) else {
            return true;
        };
        let transfers = lazy.returns_guard.get_or_init(|| {
            self.run.decode(lazy).is_none_or(|(b, _)| {
                b.tags
                    .iter()
                    .zip(&b.data)
                    .any(|(&t, d)| t == Tag::LoanClose && d[1] == loan_word::TRANSFER)
            })
        });
        *transfers
    }
    fn stream_summary(&self, c: &Callee) -> Option<(hd_tir::own::full_copy::sink::Action, u64)> {
        let summary = self.resolved_summary(self.resolvable(c)?)?;
        Some((summary.action, summary.appends))
    }
    fn declared_write(&self, c: &Callee) -> bool {
        self.declared_may_write(c)
    }
    fn has_intrinsic(&self, def: DefId) -> bool {
        self.p
            .items
            .get(def)
            .is_some_and(|item| item.intrinsic().is_some())
    }
    fn ctor_payload(&self) -> hd_base::Symbol {
        self.run.syms.intern("$payload")
    }
    fn lane_shape(&self, t: Ty) -> Option<hd_mono::lanes::Shape> {
        let s = hd_layout::vector_shape(&self.run.pool, self, t)?.ok()?;
        Some(hd_mono::lanes::Shape {
            lane: s.lane,
            lanes: s.lanes,
            mask: s.mask,
        })
    }
    fn facts_factory(&self, def: DefId) -> bool {
        matches!(
            hd_structure::generated_body(&self.run.names(), def),
            Some(hd_structure::GeneratedBody::Facts)
        )
    }
    fn dead_access(&self, b: &Body, word: u32) -> bool {
        self.checked_dead_access(b, word)
    }
}

#[cfg(test)]
mod room_bytes_tests {
    /// The range proofs bound a list's length by [`hd_wasm::ROOM_BYTES`];
    /// std's `room_bytes`, which `room` compares with, is what enforces it.
    /// A change to either side alone fails here, rather than leave a proof
    /// that removes a check which can fire.
    #[test]
    fn room_bytes_match_std() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/memory.hd");
        let text = std::fs::read_to_string(path).expect("std's memory module");
        let limit = text.find("pub fn room_bytes(").expect("its limit");
        let limits: Vec<u64> = (text[limit..].lines().skip(1).take(1))
            .filter_map(|l| l.trim().strip_prefix("0x"))
            .map(|hex| u64::from_str_radix(hex, 16).expect("a hexadecimal byte limit"))
            .collect();
        assert_eq!(limits, [hd_wasm::ROOM_BYTES], "std's room limit");
        let start = text.find("pub fn room(").expect("std.rt.memory has `room`");
        // The function's body: its indented lines, up to the next item.
        let tests: Vec<&str> = text[start..]
            .lines()
            .skip(1)
            .take_while(|l| l.is_empty() || l.starts_with(' '))
            .filter_map(|l| l.trim().strip_prefix("if bytes > "))
            .collect();
        assert_eq!(
            tests,
            ["room_bytes():"],
            "`room` must refuse more than room_bytes() bytes, in one test"
        );
    }

    /// The allocator's owner table has an entry for each page a shared heap
    /// may have, so `owner_entry` needs no bound check: std's
    /// `shared_pages` is the back end's declared maximum.
    #[test]
    fn shared_pages_match_the_declared_heap() {
        use hd_base::WasmTarget;
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/alloc.hd");
        let text = std::fs::read_to_string(path).expect("std's allocator");
        let start = text.find("fn shared_pages(").expect("its `shared_pages`");
        let body = text[start..].lines().nth(1).expect("a one-line body");
        let pages: Vec<u64> = body
            .split_whitespace()
            .filter_map(|word| u64::from_str_radix(word.strip_prefix("0x")?, 16).ok())
            .collect();
        assert_eq!(
            pages,
            [WasmTarget::Wasm64, WasmTarget::Wasm32].map(hd_wasm::shared_heap_pages),
            "a shared heap's pages on Wasm64, then on Wasm32: {body}"
        );
    }
}
