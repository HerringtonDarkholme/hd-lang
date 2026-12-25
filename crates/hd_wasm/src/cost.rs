//! What a TIR row costs once this backend lowers it, in Wasm
//! instructions: the table the inliner prices a copy by
//! (`hd_tir::inline::RowCost`), as LLVM's `InlineCost` asks
//! `TargetTransformInfo::getInstructionCost` and charges a free
//! instruction nothing.
//!
//! Each entry is what the emitter writes for the row itself, past the
//! value plumbing the local optimizer removes: an operand another row
//! computed is already on the stack, so only a local's `local.get`, a
//! constant's `const` and the row's own operation count. The table is
//! keyed on the row's tag, refined by its form (a place's root and
//! dereferences, a value's layout, an intrinsic's lowering); the match
//! over [`Tag`] has no default, so a new tag does not build until it has
//! an entry. The calibration is the `lowered_cost` test of `hd_driver`,
//! which prices every std body of a release build and compares it with
//! the instructions the build emits for it.

use hd_base::DefId;
use hd_tir::ir::{Body, IntrinsicOp, PrimOp, Proj, Ref, Root, Tag};
use hd_types::Ty;

/// What one value of a type takes to move: its Wasm values, and whether
/// the layout keeps it in memory, where a move loads and stores each of
/// them (`hd_layout::Layout::by_address`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub scalars: usize,
    pub in_memory: bool,
}

impl Shape {
    /// A value of an open type, or one whose layout is not known: one
    /// value in a local.
    pub const ONE: Shape = Shape {
        scalars: 1,
        in_memory: false,
    };
}

/// The cost table over a program: [`Lowered::row`] prices one row, with
/// the program's intrinsic keys and layouts.
pub struct Lowered<'a> {
    /// The lowering key of a body-less std item, as
    /// `hd_mono::ProgramEnv::intrinsic` gives it.
    pub intrinsic: &'a dyn Fn(DefId) -> Option<String>,
    /// The [`Shape`] of a closed type; [`Shape::ONE`] for an open one.
    pub shape: &'a dyn Fn(Ty) -> Shape,
    /// How many captured values a call of a closure of type `t` stores
    /// into the caller's frame as the callee's environment
    /// (`Em::call_value`): its image's leaves past the table slot, or 0
    /// for a function value that passes its environment as it is.
    pub closure_image: &'a dyn Fn(Ty) -> usize,
}

/// How an intrinsic lowers: what a call of it costs in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lowering {
    /// Nothing: the result is an argument's value or one of its words
    /// (`ptr_ref`, `bytes_len`), or the call is dropped.
    Free,
    /// This many instructions in place (`ptr_offset`: a size, a multiply
    /// and an add).
    Ops(u8),
    /// One call: of a runtime helper, of a body the compiler supplies, or
    /// of a host import whose codecs the import's own function holds.
    Call,
}

impl Lowering {
    #[must_use]
    pub const fn cost(self) -> usize {
        match self {
            Lowering::Free => 0,
            Lowering::Ops(n) => n as usize,
            Lowering::Call => 1,
        }
    }
}

use Lowering::{Call, Free, Ops};

/// Each intrinsic key the emitter lowers, sorted, with its lowering
/// (`Em::intrinsic`, `Em::ptr`, `Em::ptr_ref`): every key of
/// `hd_iface::intrinsics::INTRINSICS` and the seeded ones
/// (`selfhost/src/resolve/seed.hd`), which a test holds to.
pub const INTRINSICS: &[(&str, Lowering)] = &[
    ("block_on", Ops(12)),
    ("box", Call),
    ("build_id", Ops(1)),
    ("bytes_at", Ops(6)),
    ("bytes_index", Call),
    ("bytes_index_pair", Call),
    ("bytes_index_set", Call),
    ("bytes_len", Free),
    ("bytes_mismatch", Call),
    ("bytes_slice", Ops(10)),
    ("caller_args", Call),
    ("caller_location", Ops(2)),
    ("char_from_scalar", Ops(9)),
    ("char_scalar", Free),
    ("count_release", Ops(4)),
    ("count_retain", Ops(4)),
    ("crossing_run", Call),
    ("crossing_sent", Call),
    ("crossing_unique", Call),
    ("dbg_printer", Call),
    ("dbg_write", Call),
    ("debug_texts", Call),
    ("descriptor_glue_mask", Ops(1)),
    ("downcast_mut", Ops(5)),
    ("downcast_ref", Ops(5)),
    ("entry_write", Call),
    ("f32_from_bits", Ops(1)),
    ("f32_to_bits", Ops(1)),
    ("f64_from_bits", Ops(1)),
    ("f64_to_bits", Ops(1)),
    ("facts_of", Ops(1)),
    ("fn_call", Call),
    ("fn_mut_call", Call),
    ("format_int", Call),
    ("held_locks_add", Call),
    ("int_count_ones", Ops(2)),
    ("int_leading_zeros", Ops(2)),
    ("int_max", Ops(3)),
    ("int_min", Ops(3)),
    ("int_rotate_left", Ops(2)),
    ("int_rotate_right", Ops(2)),
    ("int_trailing_zeros", Ops(2)),
    ("int_widening_mul", Ops(6)),
    ("int_wrapping_add", Ops(1)),
    ("int_wrapping_mul", Ops(1)),
    ("int_wrapping_sub", Ops(1)),
    ("interface_of", Ops(1)),
    ("is_copy", Ops(1)),
    ("map_hash_seed", Ops(1)),
    ("mem_atomic_add_u32", Ops(1)),
    ("mem_atomic_add_u64", Ops(1)),
    ("mem_atomic_and_u32", Ops(1)),
    ("mem_atomic_and_u64", Ops(1)),
    ("mem_atomic_cmpxchg_u32", Ops(1)),
    ("mem_atomic_cmpxchg_u64", Ops(1)),
    ("mem_atomic_fence", Ops(1)),
    ("mem_atomic_load_u32", Ops(1)),
    ("mem_atomic_load_u64", Ops(1)),
    ("mem_atomic_notify", Ops(1)),
    ("mem_atomic_or_u32", Ops(1)),
    ("mem_atomic_or_u64", Ops(1)),
    ("mem_atomic_store_u32", Ops(1)),
    ("mem_atomic_store_u64", Ops(1)),
    ("mem_atomic_sub_u32", Ops(1)),
    ("mem_atomic_sub_u64", Ops(1)),
    ("mem_atomic_swap_u32", Ops(1)),
    ("mem_atomic_swap_u64", Ops(1)),
    ("mem_atomic_wait_u32", Ops(1)),
    ("mem_atomic_xor_u32", Ops(1)),
    ("mem_atomic_xor_u64", Ops(1)),
    ("mem_copy", Ops(1)),
    ("mem_fill", Ops(2)),
    ("mem_grow", Ops(3)),
    ("mem_load_u16", Ops(1)),
    ("mem_load_u32", Ops(1)),
    ("mem_load_u64", Ops(1)),
    ("mem_load_u8", Ops(1)),
    ("mem_new_string", Ops(4)),
    ("mem_pages", Ops(1)),
    ("mem_ref_address", Free),
    ("mem_store_u16", Ops(1)),
    ("mem_store_u32", Ops(1)),
    ("mem_store_u64", Ops(1)),
    ("mem_store_u8", Ops(1)),
    ("mem_string_bytes", Free),
    ("panic", Call),
    ("panic_message", Call),
    ("path_is_windows", Ops(1)),
    ("ptr_align_of", Ops(1)),
    ("ptr_mut", Free),
    ("ptr_needs_drop", Ops(1)),
    ("ptr_offset", Ops(3)),
    ("ptr_read", Ops(1)),
    ("ptr_ref", Free),
    ("ptr_size_of", Ops(1)),
    ("ptr_write", Ops(1)),
    ("ref_identity", Free),
    ("repl_write", Call),
    ("serve", Call),
    ("simd_all", Ops(1)),
    ("simd_any", Ops(1)),
    ("simd_bitcast", Free),
    ("simd_cast", Ops(1)),
    ("simd_cast_mask", Ops(1)),
    ("simd_count", Ops(2)),
    ("simd_dot_pairs", Ops(1)),
    ("simd_eq", Ops(1)),
    ("simd_first_n", Ops(3)),
    ("simd_first_set", Ops(3)),
    ("simd_ge", Ops(1)),
    ("simd_gt", Ops(1)),
    ("simd_interleave", Ops(1)),
    ("simd_lane", Ops(1)),
    ("simd_le", Ops(1)),
    ("simd_load", Ops(1)),
    ("simd_load_str", Ops(2)),
    ("simd_lookup16", Ops(1)),
    ("simd_lt", Ops(1)),
    ("simd_mask_splat", Ops(1)),
    ("simd_max", Ops(1)),
    ("simd_min", Ops(1)),
    ("simd_ne", Ops(2)),
    ("simd_reduce_max", Ops(6)),
    ("simd_reduce_min", Ops(6)),
    ("simd_reduce_sum", Ops(6)),
    ("simd_reverse", Ops(1)),
    ("simd_saturating_add", Ops(1)),
    ("simd_saturating_sub", Ops(1)),
    ("simd_select", Ops(1)),
    ("simd_set_lanes", Ops(4)),
    ("simd_splat", Ops(1)),
    ("simd_store", Ops(1)),
    ("simd_sum_pairs", Ops(1)),
    ("simd_swizzle_dyn", Ops(1)),
    ("simd_test", Ops(2)),
    ("simd_to_bitmask", Ops(1)),
    ("simd_widen", Ops(1)),
    ("simd_with_lane", Ops(1)),
    ("snapshot_update", Call),
    ("step_foreign", Call),
    ("step_mode", Call),
    ("step_pick", Call),
    ("step_sent", Call),
    ("string_from_bytes", Ops(2)),
    ("string_lower", Call),
    ("string_upper", Call),
    ("stub_as", Call),
    ("task_abandon", Call),
    ("task_all", Call),
    ("task_all_frame", Call),
    ("task_cleanup_frame", Call),
    ("task_idle_hook", Call),
    ("task_pending_frame", Call),
    ("task_race_frame", Call),
    ("task_step_frame", Call),
    ("task_thread_frame", Call),
    ("task_wait_cell", Call),
    ("task_wait_frame", Call),
    ("task_wait_signal", Call),
    ("test_case", Call),
    ("thread_spawn", Call),
    ("threads_reachable", Free),
    ("type_id_of", Ops(1)),
    ("type_number", Ops(1)),
    ("wire_put", Call),
    ("wire_take", Call),
];

/// The lowering of intrinsic `key`; `None` for a key the emitter does
/// not lower, an internal error where a call names it.
#[must_use]
pub fn intrinsic(key: &str) -> Option<Lowering> {
    INTRINSICS
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| INTRINSICS[i].1)
}

/// Whether block `i` of `b` ends in a `Break` out of itself.
fn ends_in_break(b: &Body, i: usize) -> bool {
    b.tags[i] == Tag::Block
        && b.record(b.data[i][0]).last().is_some_and(|&m| {
            b.tags[m as usize] == Tag::Break
                && b.label_inst.get(b.data[m as usize][0] as usize) == Some(&u32_of(i))
        })
}

/// A copy of a value in memory: its two addresses, its size and the
/// `memory.copy` (`bulk`).
const MEMORY_COPY: usize = 4;

/// A suspension point: its frame's spill and reload, the state store
/// and the resume branch (`susp`), whatever the body around it.
const SUSPEND: usize = 24;

impl hd_tir::inline::RowCost for Lowered<'_> {
    fn row(&self, b: &Body, i: usize, labelled: bool) -> usize {
        self.own(b, i, labelled) + constants(b, i)
    }

    /// A call of a body or a closure, or an intrinsic whose lowering is
    /// a call ([`Lowering::Call`]); an intrinsic lowered in place is not.
    fn lowers_to_call(&self, b: &Body, i: usize) -> bool {
        match b.tags[i] {
            Tag::CallValue => true,
            Tag::Call | Tag::DefaultCall => match b.callee(i) {
                Some(hd_tir::ir::Callee::Item { def, .. }) => {
                    (self.intrinsic)(def).is_none_or(|key| intrinsic(&key) == Some(Lowering::Call))
                }
                _ => true,
            },
            _ => false,
        }
    }

    /// The access with its first dereference gone: through one
    /// dereference, the slot's own part, its locals once scalar
    /// replacement splits the slot ([`Self::moved`]); through more, the
    /// same loads from the slot's pointer field instead of the
    /// parameter's.
    fn slot_access(&self, b: &Body, i: usize) -> usize {
        let (_, derefs, _) = Self::base(b, b.data[i][0]);
        let own = match b.tags[i] {
            Tag::Read if derefs == 1 => self.moved(b.ty[i]),
            Tag::Store if derefs == 1 => self.moved(b.value_ty(b.data[i][1]).unwrap_or(Ty::VOID)),
            _ => self.own(b, i, false).saturating_sub(1),
        };
        own + constants(b, i)
    }
}

impl Lowered<'_> {
    /// What row `i` of `b` writes itself, its constant operands aside.
    fn own(&self, b: &Body, i: usize, labelled: bool) -> usize {
        let [a, w] = b.data[i];
        match b.tags[i] {
            // A link-time constant or a table slot.
            Tag::ItemRef | Tag::ProviderGet => 1,
            Tag::Hole | Tag::Poison | Tag::Coerce | Tag::RefIdentity | Tag::Defer => 0,
            Tag::Prim => prim(a),
            // `if (result) ... else ... end` around the right operand.
            Tag::And | Tag::Or => 3,
            Tag::Call | Tag::DefaultCall => self.call(b, i),
            // The function's table slot and its environment from the
            // closure value, then `call_indirect`; a closure whose image
            // is its captures' values first stores each into the frame's
            // image area: the area's address and its `local.set`, a
            // `local.get` of it, the value and the store per capture,
            // and the address again as the argument.
            Tag::CallValue => {
                let n = b.value_ty(a).map_or(0, |t| (self.closure_image)(t));
                3 + if n == 0 { 0 } else { 5 + 3 * n }
            }
            // A trait value's type identity against a constant.
            Tag::Is => 3,
            Tag::Intrinsic => match IntrinsicOp::from_u32(a) {
                // A bounds check and a byte load (`Em::str_at`).
                // Logical discriminant conversion (including niche compare/
                // select), then a fixed expression or one indexed load.
                Some(IntrinsicOp::TagMap) => {
                    hd_tir::ir::TagMap::preview(b, w).map_or(16, |(_, plan)| tag_map_cost(&plan))
                }
                Some(IntrinsicOp::StrIndex) => {
                    if IntrinsicOp::in_range(a) {
                        2
                    } else {
                        5
                    }
                }
                Some(IntrinsicOp::Empty) => self.shape(b.ty[i]).scalars,
                Some(
                    IntrinsicOp::StrConcat
                    | IntrinsicOp::StrEq
                    | IntrinsicOp::Item
                    | IntrinsicOp::ParamOwned
                    | IntrinsicOp::CellFlag,
                )
                | None => 1,
            },
            Tag::Await | Tag::AwaitValue | Tag::AwaitAll => SUSPEND,
            // A flat value's members are its locals; one in memory
            // stores each.
            Tag::NewStruct | Tag::NewTuple | Tag::CopyStruct => self.built(b.ty[i]),
            // The tag's constant and its `local.set`, the payload's
            // values zeroed past it, and the payload as a struct's members.
            Tag::NewVariant => 3 + self.built(b.ty[i]),
            // The function's slot; a capturing one its environment's
            // allocation, a call.
            Tag::Closure => 1 + usize::from(!b.record(w).is_empty() && b.record(w)[1] != 0),
            // The vtable's static address.
            Tag::RefDyn => 1,
            Tag::Read => self.read(b, i),
            Tag::Store => self.store(b, i),
            Tag::Ref => Self::address(b, a),
            // A release of what the place holds: its value's load, the
            // test that it holds a block, and the release helper's call.
            Tag::Drop => 3,
            // A drop flag's constant and its `local.set`.
            Tag::FlagSet | Tag::FlagClear => 2,
            // The cell's allocation, a call with its size, and the value
            // stored in it.
            Tag::Box => 3,
            Tag::With => 2,
            Tag::ContextNew => 1,
            // `block ... end` for a block a `Break` names; a block that
            // only sequences its rows writes nothing, nor does one whose
            // last row breaks out of it: the local optimizer drops that
            // `br 0` before `end`, then the block no other branch names
            // (`opt::branch_shapes`), which a copy's result leaves at
            // every return. Its other breaks pay for the block.
            Tag::Block => 2 * usize::from(labelled && !ends_in_break(b, i)),
            // A cleanup suite's scope is a block its exits branch through.
            Tag::Scope => 2 * usize::from(!b.record(w).is_empty()),
            // `if ... else ... end`.
            Tag::If => 3,
            // `block loop ... br_if end end`.
            Tag::Loop => 4,
            // A break that ends the block it names falls through; another
            // break out of such a block brings it back.
            Tag::Break => match b.label_inst.get(a as usize) {
                Some(&block)
                    if b.tags.get(block as usize) == Some(&Tag::Block)
                        && b.record(b.data[block as usize][0]).last() == Some(&u32_of(i)) =>
                {
                    0
                }
                Some(&block) if ends_in_break(b, block as usize) => 3,
                _ => 1,
            },
            // One branch; `Unreachable` one trap.
            Tag::Continue | Tag::Return | Tag::Unreachable | Tag::ToArm => 1,
            // The tag's load and a `br_table`, then a block per arm.
            Tag::Match => 2 + 2 * b.record(w).len().saturating_sub(1),
            // The tag's load or the integer's, a compare chain or a
            // `br_table`, then a block per arm.
            Tag::SwitchTag | Tag::SwitchInt => 4 + 2 * b.record(w).len(),
            // The guard's condition branch.
            Tag::Guard => 1,
            // A pointer loan's end, its counter's decrement.
            Tag::LoanEnd => 1,
            // A count in place: the value's test that it holds a block,
            // then the count helper's call (`opt::inline_counts` writes
            // its fast path at the call).
            Tag::Retain => 2,
            Tag::Release => 1,
            Tag::LoanBegin | Tag::LoanClose | Tag::OwnLoans => 0,
            Tag::Vector => 1,
        }
    }

    fn shape(&self, t: Ty) -> Shape {
        if matches!(t, Ty::VOID | Ty::NEVER) {
            return Shape {
                scalars: 0,
                in_memory: false,
            };
        }
        (self.shape)(t)
    }

    /// What building a value of type `t` from its members stores: nothing
    /// for a flat one, each value for one in memory.
    fn built(&self, t: Ty) -> usize {
        let s = self.shape(t);
        if s.in_memory { s.scalars } else { 0 }
    }

    /// A move of a whole value of type `t`: a `local.get` of each of its
    /// values, or, in memory, a `memory.copy` with its two addresses and
    /// its size.
    fn moved(&self, t: Ty) -> usize {
        let s = self.shape(t);
        if s.in_memory { MEMORY_COPY } else { s.scalars }
    }

    /// A call: one `call`, or the intrinsic's lowering. An intrinsic with
    /// no entry is priced as the call it would otherwise be;
    /// `hd_driver`'s `every_intrinsic_has_a_lowering_cost` holds every key
    /// a declaration may name to an entry.
    fn call(&self, b: &Body, i: usize) -> usize {
        let Some(hd_tir::ir::Callee::Item { def, .. }) = b.callee(i) else {
            return 1;
        };
        (self.intrinsic)(def)
            .and_then(|key| intrinsic(&key))
            .map_or(1, Lowering::cost)
    }

    /// The pointer a place through a dereference starts at: `local.get`
    /// of a local root, `global.get` of a binding's, nothing for a value
    /// already on the stack; then a load for each dereference past the
    /// first, whose fields fold into the access's offset.
    fn base(b: &Body, word: u32) -> (usize, u32, bool) {
        let v = b.view(word);
        let derefs = v.derefs(b);
        let root = match v.root {
            Root::Local(_) => 1,
            Root::Global(..) => 1,
            Root::Value(_) | Root::Const(_) | Root::Ptr(_) | Root::Other => 0,
        };
        let ptr = matches!(v.root, Root::Ptr(_));
        (root + derefs.saturating_sub(1) as usize, derefs, ptr)
    }

    /// A `Read`: a flat local's values, or the loads at the place's
    /// address.
    fn read(&self, b: &Body, i: usize) -> usize {
        let (base, derefs, ptr) = Self::base(b, b.data[i][0]);
        let s = self.shape(b.ty[i]);
        if derefs == 0 && !ptr {
            // A part of a local or of a value: its own locals, or a copy
            // out of memory.
            match b.view(b.data[i][0]).root {
                Root::Value(_) | Root::Const(_) if !s.in_memory => 0,
                _ => self.moved(b.ty[i]),
            }
        } else {
            base + s.scalars
        }
    }

    /// A `Store`: a flat local's `local.set`s, or a store of each value
    /// at the place's address.
    fn store(&self, b: &Body, i: usize) -> usize {
        let t = b.value_ty(b.data[i][1]).unwrap_or(Ty::VOID);
        let (base, derefs, ptr) = Self::base(b, b.data[i][0]);
        if derefs == 0 && !ptr {
            self.moved(t)
        } else {
            base + self.shape(t).scalars
        }
    }

    /// A `Ref`: the address of a place, its base plus a field's offset;
    /// a local's own address is its frame slot's, a constant.
    fn address(b: &Body, word: u32) -> usize {
        let (base, derefs, _) = Self::base(b, word);
        let v = b.view(word);
        let offset = usize::from(v.steps(b).any(|p| matches!(p, Proj::Field(_))));
        if derefs == 0 {
            usize::from(!v.whole()).max(offset)
        } else {
            base + offset
        }
    }
}

/// An operator: one instruction, or the few its lowering writes around it
/// (`Em::prim`): a division's zero check, a negation's or a complement's
/// constant, a minimum's compare and `select`, a saturating add's
/// overflow test.
fn prim(op: u32) -> usize {
    // ruled out: the verifier rejects an unknown operator word.
    let Some(op) = PrimOp::from_u32(op) else {
        return 1;
    };
    match op {
        PrimOp::Add
        | PrimOp::Sub
        | PrimOp::Mul
        | PrimOp::Eq
        | PrimOp::Ne
        | PrimOp::Lt
        | PrimOp::Le
        | PrimOp::Gt
        | PrimOp::Ge
        | PrimOp::And
        | PrimOp::Or
        | PrimOp::BitAnd
        | PrimOp::BitOr
        | PrimOp::BitXor
        | PrimOp::Conv
        | PrimOp::Select
        // `std.num`'s power, a call.
        | PrimOp::Pow => 1,
        PrimOp::Neg | PrimOp::Not | PrimOp::Shl | PrimOp::Shr => 2,
        PrimOp::Div | PrimOp::Rem | PrimOp::Min | PrimOp::Max => 3,
        PrimOp::SatAdd | PrimOp::SatSub => 5,
    }
}

// One cached discriminant cell read plus a conservative allowance for the
// largest existing niche decode. Plan payloads are compile-time metadata;
// table width never adds runtime instructions or a per-price table scan.
fn tag_map_cost(plan: &hd_tir::ir::TagMap) -> usize {
    use hd_tir::ir::{TagMap, TagTest};
    let tag = 15;
    match plan {
        TagMap::One(_) => 1,
        TagMap::Two {
            test: TagTest::Is(_),
            ..
        } => 12,
        TagMap::Two {
            test: TagTest::Below(_) | TagTest::From(_),
            ..
        } => tag + 5,
        TagMap::Two {
            test: TagTest::Mask(_),
            ..
        } => tag + 9,
        TagMap::Line { c, d } => tag + 1 + usize::from(*d != 1) * 2 + usize::from(*c != 0) * 2,
        TagMap::Bits { w, .. } => tag + 8 + usize::from(*w > 1) * 2,
        TagMap::Table(_) => tag + 5,
    }
}

/// Runtime constant operands of row `i`, excluding encoded plan metadata.
fn constants(b: &Body, i: usize) -> usize {
    use hd_tir::ir::Op;
    if b.tags[i] == Tag::Intrinsic
        && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::TagMap)
    {
        // Only the first word is a runtime operand; the remaining constant
        // words encode the plan/static table, not emitted const operations.
        return b.record(b.data[i][1]).first().map_or(0, |&w| {
            usize::from(w != hd_tir::ir::NONE && Ref(w).as_inst().is_none())
        });
    }
    let (x, y) = b.tags[i].operands();
    let konst = |w: u32| usize::from(w != hd_tir::ir::NONE && Ref(w).as_inst().is_none());
    let side = |op: Op, w: u32| match op {
        Op::Value => konst(w),
        Op::Values => b.record(w).iter().map(|&v| konst(v)).sum(),
        _ => 0,
    };
    side(x, b.data[i][0]) + side(y, b.data[i][1])
}

fn u32_of(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::INTRINSICS;

    #[test]
    fn the_intrinsic_table_is_sorted_for_its_binary_search() {
        assert!(INTRINSICS.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
