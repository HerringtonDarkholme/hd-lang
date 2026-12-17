//! Closures and function values (`crates/hd_wasm/DESIGN.md` §23.8, §23.19,
//! job 11). A function value is the payload address of a closure object
//! `[count][descriptor][code][captures...]`: the function-table slot of
//! its code instance at offset 0, then the captures. A capture-free value
//! is one static object per code instance, whose count 0 retain and
//! release skip ([`crate::module::Module::fn_object`]). A code instance
//! takes the object first, then its parameters, then the context its
//! caller passes, which holds the providers of its type's row (`ctx.rs`). A local that a closure shares (`Shared`, one
//! that is assigned after it is captured) lives in a cell, a counted
//! object holding its value, and every holder keeps the cell's address.
//! A frame cell's local (`CaptureMode::Frame`) keeps it in a frame slot
//! instead, whose zero count word makes the holders' counts do nothing.

use crate::op::Op as I;
use hd_base::SliceSort as _;
use hd_base::{LocalId, StageResult};
use hd_mono::Target;
use hd_tir::ir::{Body, CaptureMode, NONE, Storage, Tag, box_word, local_flags, sub_flags};
use hd_types::{Ty, TyData};
use wasm_encoder::BlockType;

use super::Em;
use super::value::{Dst, Src};
use crate::layout::{Mem, Part, env_mem, mem as mem_of, strip_newtype};
use crate::module::{Sym, Val};

/// The defining `Closure` of sub-body `sub`, not an instantiation of a
/// generic local function, at type arguments `args`: the instruction,
/// whether its function suspends, and its result type. A sub-body past
/// the root is a closure's (`crates/hd_tir/DESIGN.md`, "sub-body").
pub(super) fn closure_of(input: &crate::Input<'_>, b: &Body, ci: usize) -> (usize, bool, Ty) {
    let (pool, env) = (input.pool, input.env);
    let t = b.ty[ci];
    let TyData::Fn {
        suspends, result, ..
    } = pool.get(strip_newtype(pool, env, pool.fn_view(t)))
    else {
        unreachable!("a closure's type is a function")
    };
    (ci, suspends, result)
}

/// The immutable name introduced by this closure itself. Its declaration
/// and closure share a syntax node; other captures do not. Address-taking
/// keeps the independently addressable cell and its existing ownership.
pub(super) fn self_local(recursive: &hd_tir::own::RecursiveBindings, ci: usize) -> Option<LocalId> {
    recursive.self_local(ci)
}

/// The captures of closure instruction `ci`: each local, and whether it
/// is shared through a cell (`hd_tir::own::closure_captures`).
pub(super) fn captures(
    b: &Body,
    ci: usize,
    recursive: &hd_tir::own::RecursiveBindings,
) -> Vec<(LocalId, bool)> {
    hd_tir::own::closure_captures(b, ci, recursive).collect()
}

/// Whether closure `ci`'s body runs once (`sub_flags::ONCE`): it takes
/// its captures with their counts, and its environment gives them up. A
/// crossing closure shares no cell (`fn.crossing.mode`), so every capture
/// is a value of the environment's.
pub(super) fn takes_captures(b: &Body, ci: usize) -> bool {
    b.sub_flags[b.data[ci][0] as usize] & hd_tir::ir::sub_flags::ONCE != 0
}

/// Whether each capture [`captures`] lists for closure `ci` moves into
/// the environment (`CaptureMode::Move`, the move pass's rule 5): the
/// environment takes the local's count, so the closure retains nothing.
fn moved_captures(b: &Body, ci: usize, recursive: &hd_tir::own::RecursiveBindings) -> Vec<bool> {
    let rec = b.record(b.data[ci][1]);
    let (start, n) = (rec[0] as usize, rec[1] as usize);
    let own = self_local(recursive, ci);
    (start..start + n)
        .filter(|&c| Some(b.cap_local[c]) != own)
        .map(|c| b.cap_mode.get(c) == Some(&CaptureMode::Move))
        .collect()
}

impl Em<'_, '_, '_> {
    /// Whether TIR local `l` lives in a cell.
    pub(super) fn is_cell(&self, l: usize) -> bool {
        self.cells.contains_key(&l)
    }

    /// Only a final frame slot qualifies. Storage settlement can turn
    /// a provisional slot into a heap cell with independent drop glue.
    pub(super) fn unread_slot(&self, l: usize) -> bool {
        self.b.local_flags[l] & local_flags::UNREAD_SLOT != 0 && self.slots.contains_key(&l)
    }

    /// The layout of the value in local `l`'s cell, and its counted
    /// references.
    pub(super) fn cell_mem(&self, l: usize) -> StageResult<Mem> {
        let t = self.b.local_ty[l];
        let mut m = mem_of(self.pool(), self.env(), t)?;
        if self.unread_slot(l) {
            return Ok(m);
        }
        let flags = self.cell_layout(t).map_or(0, |cell| cell.paths.len());
        if flags != 0 {
            m.align = m.align.max(4);
            m.size = (m.size.next_multiple_of(4) + u32::try_from(flags).expect("flags") * 4)
                .next_multiple_of(m.align);
        }
        Ok(m)
    }

    /// The layout of closure `ci`'s environment, whose captures are
    /// `caps`: a cell's address for a shared capture, the value for any
    /// other.
    pub(super) fn env_layout(
        &self,
        ci: usize,
        caps: &[(LocalId, bool)],
    ) -> StageResult<(Mem, Vec<Part>)> {
        // A closure's own type (`fn.closure.own-type`): its code reads the
        // environment its value's image is copied to.
        if let Some(t) = self.closure_value_type(ci) {
            return self.closure_env(t);
        }
        let fields: Vec<(Ty, bool)> = caps
            .iter()
            .map(|(l, shared)| (self.b.local_ty[l.idx()], *shared))
            .collect();
        env_mem(self.pool(), self.env(), &fields)
    }

    /// The environment of a closure whose own type's value is the tuple
    /// `repr`: its code's table slot first, at offset 0 as a closure
    /// object's, then each capture in order, as [`env_mem`] lays out any
    /// closure's. The tuple's leaves are the environment's, in the same
    /// order: only the offsets differ, since a tuple's layout reorders
    /// its fields. So a direct call's image and the closure object
    /// `fn.closure.coerce` makes are both this environment.
    /// Cost: one layout of the captures.
    pub(super) fn closure_env(&self, repr: Ty) -> StageResult<(Mem, Vec<Part>)> {
        let members = crate::layout::members(self.pool(), self.env(), repr)?;
        let fields: Vec<(Ty, bool)> = members.tys[1..].iter().map(|t| (*t, false)).collect();
        env_mem(self.pool(), self.env(), &fields)
    }

    /// A new cell for local `l`, holding the values `src` pushes, which
    /// the cell's count of them already covers: a local holding its
    /// address.
    pub(super) fn new_cell(&mut self, l: LocalId, src: &Src) -> StageResult<u32> {
        let kind = if self.slots.contains_key(&l.idx()) {
            Storage::Slot
        } else if self.static_cells.contains(&l.idx()) {
            Storage::Static
        } else {
            Storage::Cell
        };
        let at = self.make_cell(l, kind)?;
        self.fill_cell(l, at, src, Some(true))?;
        Ok(at)
    }

    /// `Box`: local `l`'s cell, made where its scope starts
    /// (`own::storage::boxes`) in the kind the statement names; a
    /// parameter's in the prologue, which moves the parameter into it.
    /// The last round's box, or the value in a slot, ends here when its
    /// declaration overwrites it (`overwrites.rs`), as the declaration
    /// store did when it made the cell. With `box_word::ZERO`, a path may
    /// leave before the declaration fills it: a payload a release reads
    /// starts clear, flags and all, which the release skips.
    pub(super) fn box_statement(&mut self, i: u32) -> StageResult<()> {
        let [local, w] = self.b.data[i as usize];
        // cost: retain the id; the same column lookups use its widened index.
        let l = local as usize;
        let Some(kind) = Storage::from_word(w) else {
            return Ok(());
        };
        // A parameter's cell, and a by-value capture's, is made at entry
        // (`param_cell`).
        if self.b.local_flags[l] & local_flags::PARAM != 0 || self.param_vals.contains_key(&l) {
            return Ok(());
        }
        let c = self.local(local)?[0];
        let was = self.f.reason.replace(hd_tir::own::Reason::Overwritten);
        if self.store_releases(self.cells[&l]) {
            if kind == Storage::Slot {
                self.release_slot(l, c)?;
            } else {
                self.f.get(c);
                self.release_cell();
            }
        }
        self.f.reason = was;
        let at = self.make_cell(LocalId::from_raw(local), kind)?;
        // A payload nothing releases needs no clearing.
        if w & box_word::ZERO != 0 && !self.unread_slot(l) && self.needs_drop(self.b.local_ty[l]) {
            ledger!("cell/made-at-entry-unused");
            let zero = self.zero_src(l)?;
            self.fill_cell(LocalId::from_raw(local), at, &zero, Some(false))?;
        }
        self.f.get(at);
        self.f.set(c);
        Ok(())
    }

    /// Pushes the zero of each value of local `l`'s type, for a cell that
    /// a capture reaches before its declaration stores into it.
    pub(super) fn zero_src(&mut self, l: usize) -> StageResult<Src> {
        let m = self.cell_mem(l)?;
        let ls: Vec<u32> = m.leaves.iter().map(|x| self.f.local(x.val)).collect();
        Ok(Src::Locals(ls))
    }

    /// The local holding local `l`'s cell, which its `Box` made.
    pub(super) fn cell_of(&mut self, l: LocalId) -> StageResult<u32> {
        Ok(self.local(l.raw())?[0])
    }

    /// Gives each local of `slots` (its `Storage::Slot` rows) a slot in the function's
    /// frame on the local stack (§23.38). A captured or dynamically
    /// dropped cell keeps its zero count and descriptor words.
    /// With `framed`, the slots are a suspending root's, in its frame
    /// object from `F_SAVED` on, before its save area (#1707).
    pub(super) fn plan_slots(&mut self, slots: &[usize], framed: bool) -> StageResult<()> {
        let mut ls = slots.to_vec();
        if ls.is_empty() {
            return Ok(());
        }
        ls.sort_stable();
        let mut size = if framed { crate::task::F_SAVED } else { 0 };
        for l in ls {
            // An unread stack slot has no drop reader or capture. Storage
            // requires every address of its storage to be a local frame
            // reference, which takes no count and can also point into a
            // field. Only the value needs space, as in a regalloc2 spill.
            // Keep distinct addresses even for zero-sized values.
            let bare = !framed
                && self.loop_slot(l)
                && self.b.local_flags[l] & local_flags::UNREAD_SLOT != 0;
            let at = if bare {
                size
            } else {
                size + crate::module::HEADER
            };
            self.slots.insert(l, at);
            let m = self.cell_mem(l)?;
            size = (at + m.size.max(u32::from(bare))).next_multiple_of(8);
        }
        if framed {
            self.susp_slots = size;
            return Ok(());
        }
        // The frame's local is made at its first use, after the
        // parameters' ([`Em::frame_base`]).
        self.frame = Some((NONE, size));
        Ok(())
    }

    /// The local holding the address of the function's frame of slots.
    pub(super) fn frame_base(&mut self) -> Option<u32> {
        if self.susp_slots != 0 {
            self.own_frame();
            return Some(super::susp::FRAME);
        }
        let (base, size) = self.frame?;
        if base != NONE {
            return Some(base);
        }
        let base = self.f.local(Val::I32);
        self.frame = Some((base, size));
        Some(base)
    }

    /// Releases the value in local `l`'s slot, whose address local `c`
    /// holds, or 0 before it is made, when its flag says it holds one: the
    /// slot's end, as the last count of a cell is the cell's.
    fn release_slot(&mut self, l: usize, c: u32) -> StageResult<()> {
        let t = self.b.local_ty[l];
        if !self.needs_drop(t) {
            return Ok(());
        }
        let m = self.cell_mem(l)?;
        // Its address says it is made and not yet released: an exit after
        // the slot's own end finds it cleared. Its whole flag guards this
        // in TIR (`hd_tir::own::elaborate`).
        self.f.get(c);
        self.f.op(I::If(BlockType::Empty));
        if !matches!(self.kind(t), crate::layout::Kind::Value) || self.cell_layout(t).is_none() {
            let ls = self.f.load_locals(c, &m.leaves);
            self.release_locals(&ls, t)?;
        } else if let Some(glue) = self.cell_glue(t, &m)? {
            // The slot's value with its drop slots, as a cell's glue
            // releases it.
            self.f.get(c);
            self.f.call(glue);
        }
        self.f.op(I::End);
        Ok(())
    }

    /// One count less on local `l`'s cell, whose address local `c` holds:
    /// for a slot, the release of the value in it.
    pub(super) fn release_cell_of(&mut self, l: usize, c: u32) -> StageResult<()> {
        if self.slots.contains_key(&l) {
            return self.release_slot(l, c);
        }
        self.f.get(c);
        self.release_cell();
        Ok(())
    }

    /// Initialize each remaining unread stack slot header once at frame
    /// entry. Loop-local unread slots have no header.
    /// cost: one walk in the storage table's local order.
    pub(super) fn init_slot_headers(&mut self, slots: &[usize]) {
        if self.susp_slots == 0 {
            for &l in slots {
                if self.unread_slot(l)
                    && !self.loop_slot(l)
                    && let Some(base) = self.frame_base()
                {
                    self.slot_header(base, self.slots[&l]);
                }
            }
        }
    }

    /// A slot materialized inside a loop (including a cold argument
    /// spill). Use the existing declaration and innermost loop columns.
    fn loop_slot(&self, l: usize) -> bool {
        self.cells
            .get(&l)
            .and_then(|&i| self.topo.loop_of.get(i as usize))
            .is_some_and(|&lp| lp != NONE)
    }

    fn slot_header(&mut self, base: u32, off: u32) {
        // A zero count word and a zero descriptor word: a `*T` that
        // reaches the slot reads its borrow state there (§23.4).
        self.f.get(base);
        self.f.op(I::I64Const(0));
        self.f.op(I::I64Store(crate::module::mem(
            crate::module::HEAP,
            u64::from(off - crate::module::HEADER),
            3,
        )));
    }

    /// A new cell of kind `kind` for local `l`, in a fresh local: a heap
    /// cell, its frame slot, or its static data. Its payload is unwritten.
    fn make_cell(&mut self, l: LocalId, kind: Storage) -> StageResult<u32> {
        let at = self.f.local(Val::I32);
        if kind == Storage::Slot
            && let Some(&off) = self.slots.get(&l.idx())
            && let Some(base) = self.frame_base()
        {
            ledger!(if self.susp_slots != 0 => "cell-made/susp-frame-slot" else "cell-made/stack-slot");
            if self.susp_slots != 0 || !self.unread_slot(l.idx()) {
                self.slot_header(base, off);
            }
            self.f.get(base);
            self.f.u32(off);
            self.f.op(I::I32Add);
            self.f.set(at);
            return Ok(at);
        }
        if kind == Storage::Static {
            ledger!("cell-made/static");
            self.static_cell(l, at)?;
            return Ok(at);
        }
        ledger!("cell-made/heap");
        let m = self.cell_mem(l.idx())?;
        let ty = self.b.local_ty[l.idx()];
        let cyclic = self.cyclic_holding(&[ty]);
        let recursive = self.recursive_object(ty);
        let glue = self.cell_glue(ty, &m)?;
        let obj = self.new_object(m.size, glue, cyclic, recursive);
        #[cfg(feature = "checked-report")]
        if self.input.runtime.report().is_some() && self.cells.contains_key(&l.idx()) {
            crate::rt::checked_kind(&mut self.f, self.m, 2);
        }
        self.f.get(obj);
        self.f.set(at);
        Ok(at)
    }

    /// Stores `src`, in local `l`'s cell layout, into the cell at `at`; its
    /// flag slots start `init`, or are left to the `FlagSet` that follows
    /// a store.
    fn fill_cell(&mut self, l: LocalId, at: u32, src: &Src, init: Option<bool>) -> StageResult<()> {
        let m = self.cell_mem(l.idx())?;
        let part = Part {
            first: 0,
            count: m.leaves.len(),
            offset: 0,
        };
        self.store_part(at, &m, part, src)?;
        self.init_cell_drop(at, l, init);
        Ok(())
    }

    /// Local `l`'s cell in static data (`Storage::Static`): a static
    /// object, a zero count word and then the value, which lives as long
    /// as the program, so no count changes it and every reference to it is
    /// one address no count reaches (`annot.handle.constants`). A checked
    /// run's teardown releases the value, as the once-cell's.
    fn static_cell(&mut self, l: LocalId, at: u32) -> StageResult<()> {
        let m = self.cell_mem(l.idx())?;
        let header = crate::module::HEADER;
        let base = self.m.static_slot(header + m.size, 8);
        let addr = base + header;
        let mut bytes = self.key.0.to_le_bytes().to_vec();
        bytes.extend_from_slice(&l.raw().to_le_bytes());
        let t = self.b.local_ty[l.idx()];
        self.note_stored(
            hd_base::hash128(&bytes),
            t,
            Some((crate::module::Address::Static(addr), m.leaves.clone())),
        )?;
        self.f.static_addr(addr);
        self.f.set(at);
        Ok(())
    }

    /// Fresh locals holding local `l`'s value, read from its cell with no
    /// count of its own: a view that lives as long as the cell's value.
    pub(super) fn cell_read(&mut self, l: LocalId) -> StageResult<Vec<u32>> {
        let m = self.cell_mem(l.idx())?;
        let c = self.cell_of(l)?;
        let ls = self.f.load_locals(c, &m.leaves);
        Ok(ls)
    }

    /// A plain read of a cell's local, `Read [$l]`: its values, a copy with its own count.
    pub(super) fn cell_get(&mut self, i: u32, l: LocalId) -> StageResult<()> {
        for x in self.cell_read(l)? {
            self.f.get(x);
        }
        self.store(i)
    }

    /// A `Store` into the whole of a cell's local. Its declaration fills
    /// the cell its `Box` made; any other store writes the cell, counting
    /// the new value before it releases the old. `NONE` stores zeros: a recursive local function's
    /// name, declared before its closure exists.
    pub(super) fn cell_set(&mut self, i: u32, l: LocalId, v: u32) -> StageResult<()> {
        // The one-use initializer plan already wrote this destination;
        // its Box still controls the slot's lifetime.
        if self.placed.contains_key(&v) && self.written.contains(&v) {
            let at = self.cell_of(l)?;
            let init = (!self.flagged(l.idx())).then_some(true);
            self.init_cell_drop(at, l, init);
            return Ok(());
        }
        // The value in the cell's layout, with the count the cell takes.
        let src = if v == NONE {
            self.zero_src(l.idx())?
        } else if self.loan_locals.contains_key(&l.idx()) {
            // An immutable frame binding stores a borrowed descriptor;
            // the ownership proof keeps its source live through every use.
            Src::Ref(v)
        } else {
            self.consumed(v)?
        };
        // The declaration fills the cell its `Box` made.
        if self.cells.get(&l.idx()) == Some(&i) {
            let c = self.local(l.raw())?[0];
            // A store the TIR flags track sets the slots after it.
            let flagged = self.flagged(l.idx());
            return self.fill_cell(l, c, &src, (v == NONE || !flagged).then_some(v != NONE));
        }
        self.cell_put(l, &src)
    }

    /// Replaces the value in local `l`'s cell with the values `src`
    /// pushes, in the cell's layout and with the count the cell takes,
    /// then releases the old one.
    pub(super) fn cell_put(&mut self, l: LocalId, src: &Src) -> StageResult<()> {
        let at = self.cell_of(l)?;
        let m = self.cell_mem(l.idx())?;
        let d = Dst::Mem(at, 0, &m.leaves);
        let old = self.old_locals(d);
        self.replace_late(d, self.b.local_ty[l.idx()], src, &old)
    }

    /// One count less on the cell address on the stack.
    pub(super) fn release_cell(&mut self) {
        self.f.helper(crate::rt::Helper::ReleaseKnown);
    }

    /// Moves parameter `l`, whose values are in `ls`, into a new cell, or
    /// its slot (`slot_locals`): the local's locals become its address.
    pub(super) fn param_cell(&mut self, l: LocalId, ls: &[u32]) -> StageResult<()> {
        // A parameter kept by address is copied from where it is.
        let t = self.b.local_ty[l.idx()];
        let src = match ls {
            &[at] if crate::layout::by_address(self.pool(), self.env(), t)? => Src::Ref(at),
            _ => Src::Locals(ls.to_vec()),
        };
        let at = self.new_cell(l, &src)?;
        self.locals.insert(l.idx(), vec![at]);
        self.param_vals.insert(l.idx(), ls.to_vec());
        Ok(())
    }

    /// `Closure`: a new closure object holding the code instance's table
    /// slot and the captures, each counted once more, or the code's static
    /// object for none.
    pub(super) fn closure(&mut self, i: u32) -> StageResult<()> {
        let Some(Target::Closure(key)) = self.calls.get(&i).cloned() else {
            unreachable!("collection selects every emitted closure's code instance");
        };
        let caps = captures(self.b, i as usize, &self.recursive_bindings);
        ledger!(if caps.iter().any(|c| c.1) => "closure/with-shared-capture");
        // A lent parameter holds no count to move: the environment
        // counts its own copy.
        let moved: Vec<bool> = moved_captures(self.b, i as usize, &self.recursive_bindings)
            .into_iter()
            .zip(&caps)
            .map(|(mv, (l, _))| mv && !self.borrowed.contains(&l.idx()))
            .collect();
        if let Some(repr) = self.closure_value_type(i as usize) {
            return self.closure_value(i, key, repr, &caps, &moved);
        }
        if caps.is_empty() {
            let k = self.m.fn_object(Sym::Inst(key));
            self.f.push(crate::module::Ins::VTable(k));
            return self.store(i);
        }
        let sub = self.b.data[i as usize][0] as usize;
        if self
            .b
            .sub_flags
            .get(sub)
            .is_some_and(|f| f & sub_flags::FRAME_ENV != 0)
        {
            return self.frame_env(i, key, &caps);
        }
        let (m, parts) = self.env_layout(i as usize, &caps)?;
        let mut srcs = Vec::new();
        for (l, shared) in &caps {
            let l32 = l.raw();
            srcs.push(Src::Locals(if *shared {
                vec![self.cell_of(*l)?]
            } else if self.is_cell(l.idx()) {
                // A copy of a local that lives in a cell only because a
                // reference refers to it.
                self.local_value(l32)?
            } else {
                self.local(l32)?
            }));
        }
        let tys: Vec<Ty> = caps.iter().map(|(l, _)| self.b.local_ty[l.idx()]).collect();
        // The literal knows whether it captures a shared cell. Its
        // value type alone cannot describe that mutable reference edge.
        let cyclic = caps.iter().any(|(_, shared)| *shared) || self.cyclic_holding(&tys);
        let fields: Vec<Option<Ty>> = caps
            .iter()
            .zip(&tys)
            .map(|((_, shared), t)| (!*shared).then_some(*t))
            .collect();
        let counted = self.payload_parts(&fields, &parts)?;
        let at = self.object_parts(&m, counted.clone(), cyclic, false);
        #[cfg(feature = "checked-report")]
        crate::rt::checked_kind(&mut self.f, self.m, 1);
        self.f.get(at);
        self.f.table_slot(Sym::Inst(key));
        self.f
            .op(I::I32Store(crate::module::mem(crate::module::HEAP, 0, 2)));
        for (s, p) in srcs.iter().zip(&parts) {
            self.store_part(at, &m, *p, s)?;
        }
        // A shared capture's slot holds its cell; a moved one, the
        // local's own count.
        // A moved part takes no count: the move put its count there.
        let moved_at: Vec<u32> = parts
            .iter()
            .zip(&moved)
            .filter(|(_, mv)| **mv)
            .map(|(p, _)| p.first_leaf())
            .collect();
        let retained: Vec<_> = counted
            .into_iter()
            .filter(|(first, _)| !moved_at.contains(first))
            .collect();
        if let Some(reason) =
            self.operation_count(i, Tag::Retain, hd_tir::ir::count::Part::Captures)
        {
            self.because(reason, |em| {
                em.retain_fields(at, &m, retained.clone());
            });
        }
        // A moved capture leaves its local empty, as a move read does.
        for (l, t) in caps
            .iter()
            .zip(&tys)
            .zip(&moved)
            .filter(|(_, mv)| **mv)
            .map(|((c, t), _)| (c.0, *t))
        {
            if self.needs_drop(t) {
                for x in self.local(l.raw())? {
                    self.f.zero(x);
                }
            }
        }
        self.f.get(at);
        self.store(i)
    }

    /// `Closure` whose environment lives in the frame
    /// (`sub_flags::FRAME_ENV`): an area of the function's frame of its
    /// own, a zero count word and a zero descriptor word as a frame slot's,
    /// so the value's retains and releases do nothing, then the code's
    /// table slot and each capture as [`Em::closure`] stores them, with no
    /// count: the ownership passes keep each captured local alive over
    /// every use of the value, which never leaves the frame. In a loop the
    /// area is the round's, which no holder outlives. One store per word
    /// and no allocation.
    fn frame_env(
        &mut self,
        i: u32,
        key: hd_base::Hash128,
        caps: &[(LocalId, bool)],
    ) -> StageResult<()> {
        ledger!("closure/frame-env");
        let (m, parts) = self.env_layout(i as usize, caps)?;
        let mut srcs = Vec::with_capacity(caps.len());
        for (l, shared) in caps {
            let l32 = l.raw();
            srcs.push(Src::Locals(if *shared {
                vec![self.cell_of(*l)?]
            } else if self.is_cell(l.idx()) {
                self.local_value(l32)?
            } else {
                self.local(l32)?
            }));
        }
        let at = self.frame_area(m.size)?;
        self.f.get(at);
        self.f.table_slot(Sym::Inst(key));
        self.f
            .op(I::I32Store(crate::module::mem(crate::module::HEAP, 0, 2)));
        for (s, p) in srcs.iter().zip(&parts) {
            self.store_part(at, &m, *p, s)?;
        }
        self.f.get(at);
        self.store(i)
    }

    /// `Coerce` of a closure's own value `a` to its signature's function
    /// value (`fn.closure.coerce`): a closure object whose payload is the
    /// value's image, as its code reads an environment, taking the value's
    /// counts. A type the signature lays out is already that value.
    pub(super) fn closure_to_fn(&mut self, i: u32, a: u32) -> StageResult<()> {
        let pool = self.pool();
        let repr = strip_newtype(pool, self.env(), self.ty_of(a));
        if !matches!(pool.get(repr), TyData::Adt(..)) {
            // The closure is already an object here (a generic body's
            // instance). A coercion the passes planned in the frame lends
            // `a`, so its value is a copy with a count of its own, which
            // whatever holds it releases.
            if self.b.closure_to_frame_fn(i as usize) {
                let src = self.retain_ref(a)?;
                self.push_src(&src)?;
                return self.store(i);
            }
            return self.same_value(i, a);
        }
        if self.b.closure_to_frame_fn(i as usize) {
            return self.frame_object(i, a, repr);
        }
        // The payload is the closure's environment, its table slot at 0.
        let (m, mut parts) = self.closure_env(repr)?;
        parts.insert(
            0,
            Part {
                first: 0,
                count: 1,
                offset: 0,
            },
        );
        let members = crate::layout::members(self.pool(), self.env(), repr)?;
        let fields: Vec<Option<Ty>> = members.tys.iter().map(|t| Some(*t)).collect();
        let counted = self.payload_parts(&fields, &parts)?;
        let cyclic = self.cyclic_holding(&members.tys);
        let at = self.object_parts(&m, counted, cyclic, false);
        let src = self.consumed(a)?;
        self.store_src(crate::module::HEAP, at, 0, &m.leaves, &src)?;
        self.f.get(at);
        self.store(i)
    }

    /// Whether coercion `i` made its object in the frame
    /// ([`Em::frame_object`]): one the passes planned there, of a closure
    /// laid out as its tuple. A drop of its value releases nothing.
    pub(super) fn frame_object_made(&self, i: usize) -> bool {
        self.b.closure_to_frame_fn(i) && {
            let pool = self.pool();
            let repr = strip_newtype(pool, self.env(), self.ty_of(self.b.data[i][0]));
            matches!(pool.get(repr), TyData::Adt(..))
        }
    }

    /// [`Em::closure_to_fn`] made in the frame
    /// (`Body::closure_to_frame_fn`): a frame area as [`Em::frame_env`]'s
    /// holding a copy of value `a`'s image, its table slot first, with no
    /// count. The coercion lends `a`, and the ownership passes keep the
    /// local it was read from alive over every use of the object.
    fn frame_object(&mut self, i: u32, a: u32, repr: Ty) -> StageResult<()> {
        let (m, _) = self.closure_env(repr)?;
        let at = self.frame_area(m.size)?;
        self.store_src(crate::module::HEAP, at, 0, &m.leaves, &Src::Ref(a))?;
        self.f.get(at);
        self.store(i)
    }

    /// A new area of the function's frame for an object of `size` payload
    /// bytes, its count and descriptor words zero as a frame slot's, so no
    /// count reaches it: a local holding its payload's address. It is the
    /// instruction's own for the whole body; in a loop each round reuses
    /// it, which the ownership passes let no holder outlive.
    fn frame_area(&mut self, size: u32) -> StageResult<u32> {
        if self.susp.is_some() || self.susp_slots != 0 {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a frame object in a body that runs over a frame object",
            ));
        }
        let (base, end) = self.frame.unwrap_or((NONE, 0));
        let off = end.next_multiple_of(8);
        let end = (off + crate::module::HEADER + size).next_multiple_of(8);
        self.frame = Some((base, end));
        self.frame_envs = true;
        let Some(base) = self.frame_base() else {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a body with a frame area has no frame",
            ));
        };
        self.f.get(base);
        self.f.op(I::I64Const(0));
        self.f.op(I::I64Store(crate::module::mem(
            crate::module::HEAP,
            u64::from(off),
            3,
        )));
        let at = self.f.local(Val::I32);
        self.f.get(base);
        self.f.u32(off + crate::module::HEADER);
        self.f.op(I::I32Add);
        self.f.set(at);
        Ok(at)
    }

    /// The run-time tuple of closure instruction `ci`'s own type
    /// (`fn.closure.own-type`), when it has one laid out by value.
    pub(super) fn closure_value_type(&self, ci: usize) -> Option<Ty> {
        let t = self.ty(u32::try_from(ci).ok()?);
        let pool = self.pool();
        matches!(pool.get(t), TyData::Closure { .. })
            .then(|| strip_newtype(pool, self.env(), t))
            .filter(|r| matches!(pool.get(*r), TyData::Adt(..)))
    }

    /// `Closure` of a closure's own type: no object. The value is the
    /// code's table slot and the captures, each counted once more as an
    /// environment's are, a shared one as its cell's address, so a call
    /// passes its image as the environment ([`Em::call_value`]).
    fn closure_value(
        &mut self,
        i: u32,
        key: hd_base::Hash128,
        repr: Ty,
        caps: &[(LocalId, bool)],
        moved: &[bool],
    ) -> StageResult<()> {
        let fields = crate::layout::members(self.pool(), self.env(), repr)?.tys[1..].to_vec();
        if fields.len() != caps.len() {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a closure's value type names other captures than its body",
            ));
        }
        let mut srcs = Vec::with_capacity(caps.len());
        for (l, shared) in caps {
            let l32 = l.raw();
            srcs.push(if *shared {
                vec![self.cell_of(*l)?]
            } else if self.is_cell(l.idx()) {
                self.local_value(l32)?
            } else {
                self.local(l32)?
            });
        }
        if let Some(reason) =
            self.operation_count(i, Tag::Retain, hd_tir::ir::count::Part::Captures)
        {
            let copies: Vec<(Vec<u32>, Ty)> = (srcs.iter().zip(&fields).zip(moved))
                .filter(|(_, mv)| !**mv)
                .map(|((ls, t), _)| (ls.clone(), *t))
                .collect();
            self.because(reason, |em| {
                copies
                    .iter()
                    .try_for_each(|(ls, t)| em.retain_locals(ls, *t))
            })?;
        }
        self.f.table_slot(Sym::Inst(key));
        for ls in &srcs {
            for l in ls {
                self.f.get(*l);
            }
        }
        // A moved capture leaves its local empty, as a move read does.
        // ruled out: a dropless moved capture here. Inline closure moves
        // donate counted Copy captures (own::moves, rule 5);
        // non-Copy captures use cells and crossing closures use Fn values.
        for ((l, _), _) in caps.iter().zip(moved).filter(|(_, mv)| **mv) {
            for x in self.local(l.raw())? {
                self.f.zero(x);
            }
        }
        self.store(i)
    }

    /// The prologue of closure `ci`'s code instance: each capture loaded
    /// from the environment, parameter `env`, into its local, as a value or
    /// a cell's address.
    pub(super) fn load_captures(&mut self, ci: usize, env: u32) -> StageResult<()> {
        if let Some(l) = self_local(&self.recursive_bindings, ci) {
            let ls = self.local(l.raw())?;
            self.f.get(env);
            self.f.set(ls[0]);
            if env == 0 {
                // The caller holds this environment throughout the call.
                self.borrowed.insert(l.idx());
            }
        }
        let caps = captures(self.b, ci, &self.recursive_bindings);
        if caps.is_empty() {
            return Ok(());
        }
        let (m, parts) = self.env_layout(ci, &caps)?;
        for ((l, shared), p) in caps.iter().zip(&parts) {
            // A capture held by value that this code's own closures share
            // has a cell here (`own::storage`): its value moves into a new
            // one, as a parameter's does. Only a body that takes its
            // captures holds one so (`fn.crossing.mode`).
            let boxed = !shared && self.is_cell(l.idx());
            assert!(
                !boxed || takes_captures(self.b, ci),
                "a lent capture in a cell"
            );
            // The environment outlives every call of the code, so a
            // reference to a copy points into it (a suspending code's
            // environment is read once, into its frame).
            if !shared && !boxed && env == 0 {
                self.env_caps.insert(l.idx(), (env, p.offset));
            }
            let ls = if boxed {
                let vs = self.vals(self.b.local_ty[l.idx()])?;
                vs.into_iter().map(|v| self.f.local(v)).collect()
            } else {
                self.local(l.raw())?
            };
            self.f
                .load_into(env, &m.leaves[p.first..p.first + p.count], &ls);
            if boxed {
                self.param_cell(*l, &ls)?;
            }
            if *shared && env == 0 {
                // A shared capture holds its cell's address. The
                // environment owns the cell; writes still replace only
                // its contents. Escaping references count themselves.
                self.borrowed.insert(l.idx());
            }
        }
        if env == 0 && takes_captures(self.b, ci) {
            self.give_up_captures(env);
        }
        Ok(())
    }

    /// After a body that runs once took the captures of its environment
    /// in local `env` (`sub_flags::ONCE`): the environment's descriptor
    /// loses its release glue, so its last release frees its block alone,
    /// whoever holds it then. One load and one store.
    pub(super) fn give_up_captures(&mut self, env: u32) {
        let desc = self.f.local(Val::I32);
        self.f.get(env);
        self.f.u32(4);
        self.f.op(I::I32Sub);
        self.f.op(I::LocalTee(desc));
        self.f.get(desc);
        self.f
            .op(I::I32Load(crate::module::mem(crate::module::HEAP, 0, 2)));
        self.f.u32(!crate::module::GLUE);
        self.f.op(I::I32And);
        self.f
            .op(I::I32Store(crate::module::mem(crate::module::HEAP, 0, 2)));
    }

    /// `CallValue`: the closure object, the arguments and the context of
    /// the callee type's row (`ctx.rs`), then an indirect call of the code
    /// at the object's offset 0, or a direct one of a closure collection
    /// resolved.
    pub(super) fn call_value(&mut self, i: u32, callee: u32, args: &[u32]) -> StageResult<()> {
        let ft = self.ty_of(callee);
        // A suspending value's code is its cold constructor, which
        // returns the frame that the call's `Suspend[T]` holds.
        let sig = self.pool().fn_view(ft);
        let TyData::Fn {
            params, suspends, ..
        } = self.pool().get(strip_newtype(self.pool(), self.env(), sig))
        else {
            unreachable!("checking calls only a function value");
        };
        let mut ps = vec![Val::I32];
        let mut tys = Vec::new();
        for p in self.pool().list_items(params).to_vec() {
            let t = p;
            ps.extend(self.vals(t)?);
            tys.push(t);
        }
        // ruled out: check_args/tuple_inputs_args already coerced each TIR
        // argument to its parameter type, so their flattened ABIs agree.
        // A closure's own type passes its value's image, in a frame on
        // the local stack for the call, as the environment.
        let pool = self.pool();
        let spilled = match pool.get(ft) {
            TyData::Closure { .. } => Some(strip_newtype(pool, self.env(), ft))
                .filter(|r| matches!(pool.get(*r), TyData::Adt(..))),
            _ => None,
        };
        let frame = match spilled {
            Some(repr) if self.susp.is_none() && self.susp_slots == 0 => {
                // The body's frame keeps one area for these images, reserved
                // at entry with its slots: a call only writes it.
                let (m, _) = self.closure_env(repr)?;
                let (base, size) = self.frame.unwrap_or((NONE, 0));
                let off = *self.closure_spill.get_or_insert(size.next_multiple_of(8));
                let need = off + crate::module::HEADER + m.size;
                self.frame = Some((base, size.max(need.next_multiple_of(8))));
                let Some(base) = self.frame_base() else {
                    return Err(hd_base::NotImplemented::bug(
                        hd_base::Stage::Emit,
                        "a body with a frame area has no frame",
                    ));
                };
                let env = self.f.local(Val::I32);
                self.f.get(base);
                self.f.u32(off + crate::module::HEADER);
                self.f.op(I::I32Add);
                self.f.set(env);
                // The code reads the captures alone: its table slot, the
                // image's first leaf, stays unwritten.
                for (k, leaf) in m.leaves.iter().enumerate().skip(1) {
                    self.f.get(env);
                    self.src(&Src::Ref(callee), k)?;
                    self.f.op(crate::layout::LeafOps::store_in(
                        *leaf,
                        crate::module::HEAP,
                        0,
                    ));
                }
                self.f.get(env);
                Some((NONE, 0, env))
            }
            Some(repr) => {
                let (m, _) = self.closure_env(repr)?;
                let size = (crate::module::HEADER + m.size).next_multiple_of(8);
                let base = self.f.local(Val::I32);
                let (enter, _) = crate::wide::frame_enter(&mut self.f, base, size);
                for ins in enter {
                    self.f.push(ins);
                }
                // A zero count and descriptor, as a frame slot's.
                self.f.get(base);
                self.f.op(I::I64Const(0));
                self.f
                    .op(I::I64Store(crate::module::mem(crate::module::HEAP, 0, 3)));
                let env = self.f.local(Val::I32);
                self.f.get(base);
                self.f.u32(crate::module::HEADER);
                self.f.op(I::I32Add);
                self.f.set(env);
                self.store_src(crate::module::HEAP, env, 0, &m.leaves, &Src::Ref(callee))?;
                self.f.get(env);
                Some((base, size, env))
            }
            None => {
                self.comp(callee, 0)?;
                None
            }
        };
        // Copy inputs and references use the common borrowed convention;
        // noncopy values retain their ownership transfer.
        self.push_args(i, args, Some(&tys), None, None)?;
        let c = self.push_fn_ctx(i, ft)?;
        ps.push(Val::I32);
        let results = self.vals(self.ty(i))?;
        if let Some(&Target::KnownClosure(key)) = self.calls.get(&i) {
            self.f.call(Sym::Inst(key));
        } else {
            // ruled out: an inline image here. Collection records every
            // CallValue of a closure's own type as KnownClosure, and only
            // that type sets `spilled` above. An indirect call has no frame.
            self.comp(callee, 0)?;
            self.f
                .op(I::I32Load(crate::module::mem(crate::module::HEAP, 0, 2)));
            self.f.call_indirect(ps, results);
        }
        if let Some((base, size, _)) = frame.filter(|f| f.0 != NONE) {
            let top = self.f.intern_global(crate::module::Global::Stack);
            self.f.get(base);
            self.f.u32(size);
            self.f.op(I::I32Add);
            self.f.push(crate::module::Ins::GlobalSet(top));
        }
        let ty = match self.pool().get(strip_newtype(self.pool(), self.env(), sig)) {
            TyData::Fn { result, .. } if !suspends => result,
            _ => self.ty(i),
        };
        self.call_results(i, ty)?;
        // The explicit ownership packet takes native components, while the
        // original value remains the carrier of lent thin-reference counts.
        // Keep its original discriminants: conditional borrowed leaves must
        // be released according to the value that was actually passed.
        if self
            .operation_count(i, Tag::Release, hd_tir::ir::count::Part::Arguments)
            .is_some()
        {
            for arg in args {
                if let Some(&(flag, _)) = self.input_transferred.get(arg) {
                    self.f.i32(1);
                    self.f.set(flag);
                }
            }
        }
        self.release_call_ctx(i, c);
        Ok(())
    }
}
