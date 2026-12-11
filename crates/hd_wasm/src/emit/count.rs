//! Counting (`crates/hd_wasm/DESIGN.md` §23.16): every place that
//! holds a counted reference owns one count. The ownership passes
//! (`docs/compiler/tir-v2.md`, "The ownership passes") decide the counts the body
//! they ran on shows ([`Em::owned`]), and this module lowers those
//! decisions to count glue: a `Read` copies, moves or borrows as its mode
//! says, a `Drop` releases (and zeroes) a value or a local, a value moves
//! into the one use that consumes it ([`Em::take_from`]), and the one exit
//! releases the sub-body's exit set. A `borrow` read takes no count, and a
//! local a borrow is stored into holds none ([`Em::prepare_own_loans`]).
//!
//! The type-indexed TIR parameter convention and final boundary plan select
//! each entry/exit operation. This module only lowers their physical walks,
//! including cancellation's stated unwind releases. It performs no separate
//! parameter, capture, trait-slot or string-slice ownership analysis.

use hd_base::{LocalId, StageResult};
use hd_layout::shims::Count;
use hd_tir::ir::count::{At, Info, Part};
use hd_tir::ir::{NONE, Place, Ref, Tag};
use hd_tir::own::Reason;
use hd_types::{Ty, TyData};

use super::Em;
use super::refs::bare_local;
use super::value::Src;
use crate::module::Val;
use crate::op::Op as I;
use crate::rt::Helper;
use wasm_encoder::BlockType;

impl Em<'_, '_, '_> {
    pub(super) fn boundary_facts(&self) -> &hd_tir::own::boundary::Counts {
        &self.boundary.counts
    }

    pub(super) fn owns_at_exit(&self, local: usize) -> bool {
        self.boundary_facts()
            .owned
            .contains(&(u32::from(self.sub_id), local))
    }

    pub(super) fn exit_owners(&self) -> &[usize] {
        self.boundary_facts()
            .exits
            .get(&u32::from(self.sub_id))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn captured_local(&self, local: usize) -> bool {
        self.boundary_facts().captures.contains(&local)
    }
    /// A conditional saved owner remembers its original presence as a
    /// nonzero pointer. Do not re-read a parameter's potentially changed tag.
    pub(super) fn release_frame_referent(&mut self, held: u32, conditional: bool) {
        if conditional {
            self.f.get(held);
            self.f.op(I::If(BlockType::Empty));
        }
        self.f.get(held);
        self.f.helper(Helper::ReleaseRef);
        if conditional {
            self.f.op(I::End);
        }
    }

    /// Reads the shared count descriptor for the current function boundary.
    pub(super) fn stated_count(&self, tag: Tag, at: At, part: Part) -> Option<Reason> {
        self.boundary_facts()
            .get(self.b.sub_root[self.sub_id as usize], tag, at, part)
            .inspect(|_| ledger!("marker/{tag:?}/{at:?}/{}", crate::ledger::variant(part)))
    }

    /// Reads a statement in the target's adjacent operation-count bundle.
    pub(super) fn operation_count(&self, target: u32, tag: Tag, part: Part) -> Option<Reason> {
        hd_tir::ir::count::operation(self.b, &self.topo, target, tag, part)
            .map(|c| Reason::from_word(c.reason))
            .inspect(|_| ledger!("marker/{tag:?}/Operation/{}", crate::ledger::variant(part)))
    }

    /// Mandatory ownership boundary fact; unlike `stated_count`, absence
    /// is not an optional action at these producer-proven sites.
    pub(super) fn required_stated_count(&self, tag: Tag, at: At, part: Part) -> Reason {
        super::required(
            self.stated_count(tag, at, part),
            "ownership must state this boundary count",
        )
    }

    /// Mandatory action in the ownership pass's adjacent operation bundle.
    pub(super) fn required_operation_count(&self, i: u32, tag: Tag, part: Part) -> Reason {
        super::required(
            self.operation_count(i, tag, part),
            "ownership must state this operation count",
        )
    }

    /// A TIR-stated count of an already constructed borrowed result.
    pub(super) fn own_retain(&mut self, value: u32) -> StageResult<()> {
        // A lent value (`Em::prepare_own_loans`) takes no count.
        if self.retained_before_result.remove(&value)
            || self.lent(value)
            || self.retain_where_read(value)?
        {
            return Ok(());
        }
        // ruled out: the retains pass (`hd_tir::own::retains`) splices a
        // Retain right after its value; lowering stores that value or
        // records its earlier retain above.
        assert!(
            self.vals.contains_key(&value),
            "a Retain must follow a constructed or pre-retained value"
        );
        let locals = self.vals[&value].clone();
        self.retain_locals(&locals, self.ty_of(value))
    }

    /// The stated `Retain` of copy read `value` whose bits lie in memory:
    /// counted where they lie, by the type's in-place retain shim on the
    /// address (Swift lowers `copy_addr` so, and `initializeWithCopy`
    /// reads the source in place), one argument, not every leaf. A read
    /// that only passes its address on ([`Em::forwarded`]) has no leaves;
    /// one loaded from memory ([`Em::copied_from`]) is counted there when
    /// its type is kept by address. Its `Retain` follows it at once
    /// (`hd_tir::own::retains`), so the place still holds those bits.
    /// Whether `value` is one.
    fn retain_where_read(&mut self, value: u32) -> StageResult<bool> {
        let t = self.ty_of(value);
        let (at, off) = if let Some(&at) = self.mem_vals.get(&value) {
            at
        } else {
            let Some(at) = self.copied_from.remove(&value) else {
                return Ok(false);
            };
            let counted = crate::rt::counted_of(self.input, self.m, t)?;
            if !matches!(counted, crate::rt::Counted::Shims(s) if s.retain_at) {
                return Ok(false);
            }
            at
        };
        let leaves = crate::layout::mem(self.pool(), self.env(), t)?.leaves;
        self.count_value(Lies::Mem(at, off, &leaves), t, true)?;
        Ok(true)
    }

    /// A count statement of a lowered body (a shim) on `value`, as the walk
    /// helpers counted: an address by the runtime's own count call, which
    /// tests null itself, and a part with its own shim by that shim. Inline
    /// fast paths belong at an ordinary body's count sites, not in glue.
    pub(super) fn lowered_count(&mut self, i: u32, value: u32, retain: bool) -> StageResult<()> {
        let t = self.ty(value);
        // The statement's reason word states the portion it counts, and
        // whether its value is a `&mut` of the part, counted in place:
        // the reference, which nothing else reads, is computed here.
        let reason = Info::read(self.b, i as usize).map_or(0, |c| c.reason);
        let portion = hd_layout::shims::Portion::from_reason(reason);
        if reason & hd_layout::shims::IN_PLACE != 0 {
            self.comp(value, 0)?;
            let at = self.f.local(crate::module::Val::I32);
            self.f.set(at);
            let TyData::Ref { inner, .. } = self.input.pool.get(t) else {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "an in-place count of a value that is no reference",
                ));
            };
            let shim = crate::rt::in_place_shim(self.input, self.m, inner, portion, retain)?;
            self.f.get(at);
            self.f.call(shim);
            return Ok(());
        }
        // A nested enum may remain a lazy borrow of its place, with only
        // its discriminant in a local. Its explicit shim count still acts
        // on the payload where it lies, like rustc's drop_in_place.
        // Cost: constant map probes; count_portion reads only counted leaves.
        let memory = self
            .lazy
            .get(&value)
            .map(|place| (place.at, place.off))
            .or_else(|| self.mem_vals.get(&value).copied());
        if let Some((at, off)) = memory {
            let leaves = crate::layout::mem(self.pool(), self.env(), t)?.leaves;
            return self.count_portion(Lies::Mem(at, off, &leaves), t, retain, portion);
        }
        let Some(ls) = self.vals.get(&value).cloned() else {
            return Ok(());
        };
        self.count_portion(Lies::Locals(&ls), t, retain, portion)
    }

    /// One count more (`retain`) or less on `portion` of the value of `t`
    /// where it lies: in locals, an address's count call or its shim; in
    /// memory, its in-place shim on its address, or the leaves its count
    /// reads, each loaded where it is read (`rt::Counted::emit_at`).
    pub(super) fn count_portion(
        &mut self,
        lies: Lies<'_>,
        t: Ty,
        retain: bool,
        portion: hd_layout::shims::Portion,
    ) -> StageResult<()> {
        let counted = crate::rt::counted_of_portion(self.input, self.m, t, portion)?;
        match lies {
            Lies::Locals(ls) => {
                counted.emit(&mut self.f, self.m, &|f, k| f.get(ls[k as usize]), retain);
            }
            Lies::Mem(at, base, leaves) => {
                let off = base + leaves.first().map_or(0, |l| l.offset) - counted.first_offset();
                counted.emit_at(
                    &mut self.f,
                    self.m,
                    &|f| super::indirect::address(f, at, off),
                    &|f, k| lies.push(f, k),
                    retain,
                );
            }
        }
        Ok(())
    }

    /// Whether `value` is lent, so a count statement on it counts nothing:
    /// never in a [`hd_tir::ir::Phase::Lowered`] body, whose count
    /// statements are its counts, on borrowed values too.
    fn lent(&self, value: u32) -> bool {
        self.b.phase != hd_tir::ir::Phase::Lowered && self.loans.contains(&value)
    }

    /// Whether the passes state a `Retain` of `value`'s result right after
    /// it.
    pub(super) fn has_result_retain(&self, value: u32) -> bool {
        hd_tir::ir::count::following(self.b, &self.topo, value, Tag::Retain)
            == Some(Info::new(At::Value, Part::Result, 0))
    }

    /// Whether `Store` `i` releases what its place holds.
    pub(super) fn store_releases(&self, i: u32) -> bool {
        hd_tir::ir::count::following(self.b, &self.topo, i, Tag::Release)
            == Some(Info::new(At::Operation, Part::Result, 3))
    }

    /// Whether the store being emitted releases its old value: a `Store` by
    /// its statement, and an instruction that replaces an entry always.
    pub(super) fn releases_old(&self) -> bool {
        self.emitting
            .last()
            .is_none_or(|&i| self.b.tags[i as usize] != Tag::Store || self.store_releases(i))
    }

    /// An owned body's `borrow` reads and binding locals
    /// (`docs/compiler/tir-v2.md`, "Borrow"): a borrow takes no count, so
    /// it joins [`Em::loans`], and its read lowers
    /// as a copy's would with no count. One through a reference takes no
    /// count ([`crate::rt::ref_lend`]). A local the passes store a borrow
    /// into holds no count ([`Em::loan_locals`]): its stores and `Drop`s
    /// count nothing.
    pub(super) fn prepare_own_loans(&mut self) -> StageResult<()> {
        use hd_tir::ir::place;
        // The TIR boundary pass decided what lends (`own::boundary`).
        let boundary = std::sync::Arc::clone(&self.boundary);
        let rows = &boundary.subs[usize::from(self.sub_id)];
        self.loans.extend(rows.loans.iter().copied());
        for x in std::sync::Arc::clone(&self.rows).iter().copied() {
            let i = x as usize;
            let [a, w] = self.b.data[i];
            if self.b.tags[i] == Tag::CallValue
                && self
                    .operation_count(x, Tag::Release, Part::Arguments)
                    .is_some()
            {
                // Its arguments, not its provider footer.
                for (arg, borrowed) in self.input_carriers(a, self.b.call_args(i))? {
                    if Ref(arg).as_inst().is_some()
                        && self.env().function_input(self.ty_of(arg)).transfer
                        && !self.input_transferred.contains_key(&arg)
                    {
                        let flag = self.f.local(Val::I32);
                        self.input_transferred.insert(arg, (flag, borrowed));
                    }
                }
            }
            // A borrowed read or selected parameter stores its loan.
            if self.b.tags[i] == Tag::Store
                && let Some(w) = self.b.loan_value(w)
            {
                let p = self.b.view(a);
                let l = p.whole().then(|| p.local()).flatten().map(|l| l as usize);
                // A borrow of all of another such local holds that
                // one's read, whose fresh value its kept `Drop`s
                // release (`hd_tir::own::derive`'s bindings).
                if let Some(l) = l
                    && self.loans.contains(&w)
                {
                    let read = self.b.loan_read(w);
                    let from = read.map(|r| self.b.data[r as usize][0]);
                    let held = from
                        .filter(|from| from & place::BARE_LOCAL != 0)
                        .and_then(|from| self.loan_locals.get(&bare_local(self.b, from).idx()))
                        .copied();
                    self.loan_locals.insert(l, held.unwrap_or(w));
                }
            }
        }
        Ok(())
    }

    /// Borrowed portions of each physical source argument. A tuple spread
    /// follows its concrete flattened parameters, so Copy fields stay with
    /// the caller while adjacent unique fields transfer to their callees.
    fn input_carriers(&self, callee: u32, args: &[u32]) -> StageResult<Vec<(u32, super::Carried)>> {
        let TyData::Fn { params, .. } = self.pool().get(crate::layout::strip_newtype(
            self.pool(),
            self.env(),
            self.pool().fn_view(self.ty_of(callee)),
        )) else {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "function-value argument carrier has a non-function callee",
            ));
        };
        let params: Vec<_> = self.pool().list_items(params).to_vec();
        crate::work::loan_queries(args.len() + params.len());
        if params.len() == args.len() {
            return Ok(args
                .iter()
                .map(|&arg| {
                    let t = self.ty_of(arg);
                    let lent = hd_layout::shims::input_portions(self.pool(), self.env(), t).0;
                    (arg, lent.map_or_default(|p| vec![(0, t, p)]))
                })
                .collect());
        }
        let mut out = Vec::with_capacity(args.len());
        let mut parameter = 0;
        for &arg in args {
            let width = u32::try_from(self.vals(self.ty_of(arg))?.len()).map_err(|_| {
                hd_base::NotImplemented::bug(hd_base::Stage::Emit, "argument ABI width exceeds u32")
            })?;
            let mut offset = 0;
            let mut borrowed = Vec::new();
            while parameter < params.len() {
                crate::work::loan_queries(1);
                let t = params[parameter];
                let len = u32::try_from(self.vals(t)?.len()).map_err(|_| {
                    hd_base::NotImplemented::bug(
                        hd_base::Stage::Emit,
                        "parameter ABI width exceeds u32",
                    )
                })?;
                if len > width - offset {
                    break;
                }
                if let Some(p) = hd_layout::shims::input_portions(self.pool(), self.env(), t).0 {
                    borrowed.push((offset, t, p));
                }
                offset += len;
                parameter += 1;
            }
            if offset != width {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "spread argument does not partition into whole parameter ABIs",
                ));
            }
            out.push((arg, borrowed));
        }
        if parameter != params.len() {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "spread argument carrier leaves unfilled parameters",
            ));
        }
        Ok(out)
    }

    /// The counted references of a `t` value, when the program counts.
    pub(super) fn counted(&self, t: Ty) -> bool {
        crate::layout::counted(self.pool(), self.env(), t)
    }

    /// Whether a value of `t` counts as one known address (a thin counted
    /// reference, a box): its count is its payload's.
    pub(super) fn known_address(&mut self, t: Ty) -> StageResult<bool> {
        Ok(matches!(
            crate::rt::counted_of(self.input, self.m, t)?,
            crate::rt::Counted::Address { known: true, .. } | crate::rt::Counted::Coll { .. }
        ))
    }

    /// Whether `t` is a thin local reference (`ref.count.local`) in a
    /// program that counts: a plain address, which counts nothing, though
    /// one may own the object it names ([`Em::owned_refs`]).
    pub(super) fn local_ref(&self, t: Ty) -> bool {
        matches!(
            self.kind(t),
            crate::layout::Kind::Ref {
                fat: false,
                whole: false,
                ..
            }
        )
    }

    /// Whether `t` is a `&dyn` or `&mut dyn`: a fat local reference, which
    /// counts nothing (`ref.count.local`), though one may own the trait
    /// value it is ([`Em::owned_refs`]).
    pub(super) fn fat_local_ref(&self, t: Ty) -> bool {
        matches!(
            self.kind(t),
            crate::layout::Kind::Ref {
                fat: true,
                whole: false,
                ..
            }
        )
    }

    /// Releases the object that local reference `t` in locals `ls` owns
    /// ([`Em::owned_refs`]): a thin one's new object, or the data of the
    /// trait value a `&dyn` is.
    fn release_owned_ref(&mut self, ls: &[u32], t: Ty) -> StageResult<()> {
        if let Some((target, true)) = self.cx().reference(t) {
            return self.release_locals(ls, target);
        }
        self.f.get(ls[0]);
        self.f.helper(Helper::ReleaseKnown);
        Ok(())
    }

    /// Whether releasing a value has work: reference counts, a
    /// `std.rt.Drop` hook on an inline value, or one on an inline field.
    /// A thin local reference counts nothing, but its end ends its loans
    /// and releases an object it owns, so it has work too: this is the
    /// ownership passes' walk ([`crate::layout::walk`]), not the count's.
    pub(super) fn needs_drop(&self, t: Ty) -> bool {
        self.cx().tracked(t) || crate::layout::holds_drop(self.pool(), self.env(), t)
    }

    /// Whether a new object of type `t` (a self-recursive enum's cell, a
    /// list's or a map's) takes part in cycle collection
    /// (`crate::cycle`).
    pub(super) fn cyclic_object(&self, t: Ty) -> bool {
        crate::cycle::object(self.pool(), self.env(), t)
    }

    /// Whether an object's release can reach the same release glue again.
    pub(super) fn recursive_object(&self, t: Ty) -> bool {
        crate::cycle::recursive_object(self.pool(), self.env(), t)
    }

    /// Whether a new object holding values of `parts`, which only an open
    /// value can hold, takes part in cycle collection (`crate::cycle`).
    pub(super) fn cyclic_holding(&self, parts: &[Ty]) -> bool {
        crate::cycle::holding(self.pool(), self.env(), parts)
    }

    /// One count more (`retain`) or less on each counted reference of the
    /// value in locals `ls` of type `t`; a collection's is a count on its
    /// buffer (`types.coll.value`). On retain, `ls` holds borrowed bits to
    /// which the new count gives an owner; the reserved word stays 0.
    pub(super) fn count_locals(&mut self, ls: &[u32], t: Ty, retain: bool) -> StageResult<()> {
        self.count_value(Lies::Locals(ls), t, retain)
    }

    /// [`Em::count_locals`] of the value where it lies ([`Lies`]).
    pub(super) fn count_value(&mut self, lies: Lies<'_>, t: Ty, retain: bool) -> StageResult<()> {
        ledger!(if self.counted(t) || crate::layout::holds_drop(self.pool(), self.env(), t) =>
            "count/{}/at-{}/{:?}", if retain { "retain" } else { "release" },
            self.emitting.last().map_or("none", |&i| self.b.tags[i as usize].name()),
            self.f.reason);
        let start = self.f.body.len();
        // A `*dyn`'s data count, through the page table, stands by
        // design; a `&dyn` counts nothing.
        let reason = if self.cx().reference(t).is_some_and(|(_, fat)| fat) {
            Some(Reason::ByDesign)
        } else {
            self.f.reason
        };
        let was = std::mem::replace(&mut self.f.reason, reason);
        self.assert_reason_fact(t);
        let result = self.count_locals_inner(lies, t, retain);
        self.f.reason = was;
        if result.is_ok() && self.f.origins.is_some() {
            let subject = crate::views::count_subject(self.pool(), self.env(), t);
            self.f.note_count(
                start,
                u32::try_from(self.b.anchor_len()).expect("TIR instructions"),
                if retain {
                    crate::views::CountAction::Retain
                } else {
                    crate::views::CountAction::Release
                },
                &subject,
                reason,
            );
        }
        result
    }

    /// A checked build's test of the named reason on the count of a `t`
    /// value, from a fact of the code writing it: what `Overwritten`
    /// replaces has its store's `Release`, `Cancelled` and a frame's
    /// `ByDesign` only run where a suspending body ends, `ByDesign` otherwise
    /// counts a `*dyn`'s data.
    fn assert_reason_fact(&self, t: Ty) {
        if cfg!(target_arch = "wasm32") || !self.f.names_counts {
            return;
        }
        let Some(reason) = self.f.reason else {
            return;
        };
        let at = self.emitting.last().copied();
        let holds = match reason {
            Reason::Overwritten => {
                at.is_some_and(|i| self.b.tags[i as usize] != Tag::Store || self.store_releases(i))
            }
            Reason::Cancelled => self.susp.is_some(),
            Reason::ByDesign => {
                self.cx().reference(t).is_some_and(|(_, fat)| fat) || self.susp.is_some()
            }
            _ => true,
        };
        assert!(
            holds,
            "{}: a count named {} has no such fact at this site",
            self.f.name, reason,
        );
    }

    /// A checked build's test that what a cancellation releases is what the
    /// body says a suspension point may hold: a value in the unwind set, a
    /// local in the exit set of this sub-body.
    pub(super) fn assert_cancelled(&self, root: &super::drop_flags::Root) {
        use super::drop_flags::Root;
        if cfg!(target_arch = "wasm32")
            || !self.f.names_counts
            || self.f.reason != Some(Reason::Cancelled)
        {
            return;
        }
        let holds = match *root {
            Root::Value(v) => self.boundary_facts().unwound.contains(&v),
            Root::Local(l) => self.owns_at_exit(l),
        };
        assert!(
            holds,
            "{}: a cancelled release of what no suspension point holds",
            self.f.name
        );
    }

    /// Runs `f` with `reason` as the reason of the count code it writes
    /// ([`crate::module::Func::reason`]).
    pub(super) fn because<T>(&mut self, reason: Reason, f: impl FnOnce(&mut Self) -> T) -> T {
        let was = self.f.reason.replace(reason);
        let out = f(self);
        self.f.reason = was;
        out
    }

    fn count_locals_inner(&mut self, lies: Lies<'_>, t: Ty, retain: bool) -> StageResult<()> {
        let kind = if retain {
            hd_layout::shims::Shim::Retain
        } else {
            hd_layout::shims::Shim::Release
        };
        let (count, shape, _) = (self.input.shim)(t, kind, hd_layout::shims::Portion::All, false)?;
        let (index, known) = match count {
            Count::None => return Ok(()),
            Count::Address { index, known } => (index, known),
            Count::Parts | Count::Call => {
                let _ = shape;
                return self.count_portion(lies, t, retain, hd_layout::shims::Portion::All);
            }
        };
        lies.push(&mut self.f, index);
        if known {
            if retain && hd_mono::holds_coll(self.pool(), self.env(), t) {
                self.f.helper(Helper::RetainColl);
            } else if retain {
                self.f.helper(Helper::RetainKnown);
            } else if let Some(&d) = self.emitting.last()
                && self.b.tags[d as usize] == Tag::Drop
                && hd_tir::ir::drop_word::fresh(self.b.data[d as usize][1])
            {
                self.f.helper(Helper::ReleaseFresh);
            } else {
                crate::rt::release_call(&mut self.f, crate::layout::Addr::Known);
            }
        } else {
            self.ref_count(retain);
        }
        Ok(())
    }

    /// In checked mode, notes top-level binding `h` of type `t`, in static
    /// slot `slot` when some reference refers to it, as one whose counted
    /// references the audit at exit releases (`crates/hd_wasm/DESIGN.md`
    /// §23.24).
    pub(super) fn note_stored(
        &mut self,
        h: hd_base::Hash128,
        t: Ty,
        slot: Option<(crate::module::Address, Vec<crate::layout::Leaf>)>,
    ) -> StageResult<()> {
        if self.input.runtime.checked.is_none() {
            return Ok(());
        }
        let counted = crate::rt::counted_of(self.input, self.m, t)?;
        if !counted.counts() {
            return Ok(());
        }
        let vals = self.vals(t)?;
        self.m.edit(crate::module::Edit::Stored(
            h,
            crate::module::Stored {
                vals,
                counted,
                slot,
            },
        ));
        Ok(())
    }

    /// One count more or less on the address on the stack.
    fn ref_count(&mut self, retain: bool) {
        if retain {
            self.f.count_call(
                crate::module::Sym::Inst(self.input.runtime.retain),
                crate::views::CountAction::Retain,
            );
        } else {
            self.f.helper(Helper::ReleaseRef);
        }
    }

    /// One count more or less on TIR local `l`'s value in `ls`: its
    /// cell's, when it lives in one.
    pub(super) fn count_local(&mut self, l: usize, ls: &[u32], retain: bool) -> StageResult<()> {
        if self.is_cell(l) {
            self.assert_cancelled(&super::drop_flags::Root::Local(l));
            // A slot has one holder, its local (`closure::slot_locals`).
            if self.slots.contains_key(&l) {
                // ruled out: only captures request a retained local; storage::run
                // gives their child-body storage cells, while slots belong to sub 0.
                assert!(
                    !retain,
                    "storage::run and closure::slot_locals: a slot has only its local holder"
                );
                return self.release_cell_of(l, ls[0]);
            }
            self.f.get(ls[0]);
            self.f.helper(if retain {
                Helper::RetainKnown
            } else {
                Helper::ReleaseKnown
            });
            return Ok(());
        }
        let t = self.b.local_ty[l];
        self.count_locals(ls, t, retain)
    }

    pub(super) fn retain_locals(&mut self, ls: &[u32], t: Ty) -> StageResult<()> {
        self.count_locals(ls, t, true)
    }

    pub(super) fn release_locals(&mut self, ls: &[u32], t: Ty) -> StageResult<()> {
        self.count_locals(ls, t, false)
    }

    /// The `t` value in locals `ls`, which keep it, as a copy with counts
    /// of its own for another place: the same locals, one count more.
    pub(super) fn copy_locals(&mut self, ls: &[u32], t: Ty) -> StageResult<Vec<u32>> {
        self.retain_locals(ls, t)?;
        Ok(ls.to_vec())
    }

    /// Value `r` as a copy with counts of its own, for a place that keeps
    /// it ([`Em::copy_locals`]). A constant is static data, which has no
    /// count.
    pub(super) fn retain_ref(&mut self, r: u32) -> StageResult<Src> {
        if r == NONE
            || Ref(r).as_inst().is_none()
            || !self.cx().tracked(self.ty_of(r))
            || self.short_holders.contains(&r)
        {
            return Ok(Src::Ref(r));
        }
        let ls = self.computed(r);
        Ok(Src::Locals(self.copy_locals(&ls, self.ty_of(r))?))
    }

    /// Operand `r` for the instruction being emitted, which consumes it:
    /// moved in at its only use ([`Em::take`]), else a copy with counts of
    /// its own ([`Em::retain_ref`]).
    pub(super) fn consumed(&mut self, r: u32) -> StageResult<Src> {
        if self.take(r) {
            return Ok(Src::Ref(r));
        }
        self.retain_ref(r)
    }

    /// Stores the values on the stack as instruction `i`'s. A copy's
    /// count is its stated `Retain` (`Em::own_retain`). The value is
    /// consumed or dropped, and zeroed, before its instruction runs again.
    pub(super) fn store(&mut self, i: u32) -> StageResult<()> {
        let ls = self.slot(i)?;
        for l in ls.iter().rev() {
            self.f.set(*l);
        }
        if let Some(&(flag, _)) = self.input_transferred.get(&i) {
            self.f.zero(flag);
        }
        Ok(())
    }

    /// Whether operand `r` moves its count into the instruction being
    /// emitted, which consumes it ([`Em::take_from`]): then no count is
    /// taken for the consumer, and `r`'s locals are zeroed once the
    /// instruction has read them ([`Em::settle`]).
    pub(super) fn take(&mut self, r: u32) -> bool {
        let Some(&u) = self.emitting.last() else {
            return false;
        };
        self.take_from(r, u)
    }

    /// Zeroes the locals of the operands whose counts moved into
    /// instruction `u` ([`Em::take`]).
    pub(super) fn settle(&mut self, u: u32) {
        let (done, rest): (Vec<_>, Vec<_>) = self.moving.drain(..).partition(|m| m.0 == u);
        self.moving = rest;
        for (_, r) in done {
            self.zero_locals_of(r);
        }
    }

    /// Zeroes moved value `r`'s locals now, before a branch leaves the
    /// instruction that took it.
    pub(super) fn settle_value(&mut self, r: u32) {
        self.moving.retain(|m| m.1 != r);
        self.zero_locals_of(r);
    }

    fn zero_locals_of(&mut self, r: u32) {
        // Only a suspending body's cancelled way out reads a moved value's
        // locals again: a point's cancel block releases every value that
        // may hold a count there, and the zero says this one holds nothing.
        // A value is never dropped after its move, so outside a frame
        // nothing else tests it.
        if self.susp.is_some() {
            ledger!("susp/zero-moved-value-for-cancel");
            for l in self.vals.get(&r).cloned().unwrap_or_default() {
                self.f.zero(l);
            }
        }
    }

    /// Releases value `x`'s count, when it holds a counted value, and
    /// zeroes its locals.
    pub(super) fn release_value(&mut self, x: u32) -> StageResult<()> {
        let Some(ls) = self.vals.get(&x).cloned() else {
            return Ok(());
        };
        let t = self.ty(x);
        if !self.needs_drop(t) {
            return Ok(());
        }
        let transferred = self.input_transferred.get(&x).cloned();
        if let Some((flag, borrowed)) = &transferred {
            let flag = *flag;
            self.f.get(flag);
            self.f.op(crate::op::Op::If(wasm_encoder::BlockType::Empty));
            for &(off, pt, portion) in borrowed {
                let n = self.vals(pt)?.len();
                let at = off as usize;
                self.count_portion(Lies::Locals(&ls[at..at + n]), pt, false, portion)?;
            }
            self.f.op(crate::op::Op::Else);
        }
        // A value the TIR rows lend (`own::boundary`, `short`) lowers that
        // fact; one only the emitter lends is its own decision.
        #[cfg(feature = "ledger")]
        let row = &self.boundary.subs[usize::from(self.sub_id)];
        ledger!(if self.owned_refs.contains(&x) => "drop-value/owned_refs"
            else if !self.loans.contains(&x) => "drop-value/release"
            else if row.loans.contains(&x)
                || row.short.iter().any(|m| m.values.contains(&x)) => "drop-value/lent-row"
            else "drop-value/skipped-loan");
        ledger!(if transferred.is_some() => "drop-value/input-transferred-flag");
        if self.owned_refs.contains(&x) {
            self.release_owned_ref(&ls, t)?;
        } else if !self.lent(x) {
            self.release_drop_place(&ls, t, &Self::value_place(x))?;
        }
        if let Some((flag, _)) = transferred {
            self.f.op(crate::op::Op::End);
            self.f.zero(flag);
        }
        for l in ls {
            self.f.zero(l);
        }
        Ok(())
    }

    /// An exit set's `Drop` of local `l` (`hd_tir::own::elaborate`): it ends
    /// the body, so its locals stay as they are.
    fn release_exit(&mut self, l: LocalId) -> StageResult<()> {
        crate::work::exit_rows(1);
        if self.borrowed.contains(&l.idx()) || self.mem_release(l.idx())? {
            return Ok(());
        }
        match self.locals.get(&l.idx()).cloned() {
            Some(ls) => self.release_owned_local(l, &ls),
            None => Ok(()),
        }
    }

    /// Releases TIR local `l`'s count, when it holds a counted value, and
    /// zeroes its locals.
    pub(super) fn release_local(&mut self, l: LocalId) -> StageResult<()> {
        if self.borrowed.contains(&l.idx()) || self.mem_release(l.idx())? {
            return Ok(());
        }
        let Some(ls) = self.locals.get(&l.idx()).cloned() else {
            return Ok(());
        };
        if !self.is_cell(l.idx()) && !self.needs_drop(self.b.local_ty[l.idx()]) {
            return Ok(());
        }
        self.release_owned_local(l, &ls)?;
        for x in ls {
            self.f.zero(x);
        }
        Ok(())
    }

    /// Releases the count local `l` (Wasm locals `ls`) holds. A binding
    /// local ([`Em::loan_locals`]) holds a borrow, with no count.
    fn release_owned_local(&mut self, l: LocalId, ls: &[u32]) -> StageResult<()> {
        if self.owned_locals.contains(&l.idx()) {
            let t = self.b.local_ty[l.idx()];
            if self.fat_local_ref(t) {
                return self.release_owned_ref(ls, t);
            }
            self.f.get(ls[0]);
            self.f.op(crate::op::Op::If(wasm_encoder::BlockType::Empty));
            self.f.get(ls[0]);
            self.f.helper(Helper::ReleaseKnown);
            self.f.op(crate::op::Op::End);
            return Ok(());
        }
        match self.loan_locals.get(&l.idx()) {
            None if !self.is_cell(l.idx()) => {
                self.release_drop_place(ls, self.b.local_ty[l.idx()], &Place::local(l))
            }
            None => self.count_local(l.idx(), ls, false),
            Some(_) => Ok(()),
        }
    }

    /// Whether the function holds a counted reference anywhere: a
    /// parameter, a local or an instruction's value. Only then does it
    /// count, and its returns go through its exit.
    pub(super) fn counts_anything(&self) -> bool {
        let b = self.b;
        self.borrow_needs_exit()
            || !self.cells.is_empty()
            || (0..b.local_ty.len()).any(|l| self.needs_drop(b.local_ty[l]))
            || (0..=u32::MAX)
                .take(b.ty.len())
                .any(|i| self.needs_drop(self.ty(i)))
    }

    /// Releases what the function owns at its one exit: its sub-body's
    /// exit set.
    pub(super) fn release_all(&mut self) {
        let outer = self.f.origin_at;
        self.f.origin_at = self.f.origin_root;
        let was = self.f.reason;
        self.release_all_inner();
        self.f.reason = was;
        self.f.origin_at = outer;
    }

    /// The backend's part of the exit: the frame's saved referents and
    /// wakers. The exit set runs in the body (`hd_tir::own::elaborate`).
    fn release_all_inner(&mut self) {
        // Saved reference-object slots have their own normal-exit contract.
        for saved in self.frame_refs.clone() {
            // ruled out: own::referent states this saved reference's Exit release.
            let reason = self.required_stated_count(
                Tag::Release,
                At::Exit,
                Part::Referent(saved.local.raw()),
            );
            self.because(reason, |em| {
                for (conditional, held) in saved.conditional.iter().copied().zip(saved.held) {
                    em.release_frame_referent(held, conditional);
                }
            });
        }
        let nodes = self.susp.as_ref().map_or_default(super::susp::Susp::wakers);
        for (node, i) in nodes {
            self.count_point_ref(i, Part::Waker, node, false);
        }
    }
}

impl Em<'_, '_, '_> {
    /// In an owned body: whether value `r`, which `user` consumes, moves
    /// its count into the instruction or block being emitted. It is
    /// zeroed once `user` has read it ([`Em::settle`]).
    pub(super) fn take_from(&mut self, r: u32, user: u32) -> bool {
        if !self.counting
            || r == NONE
            || Ref(r).as_inst().is_none()
            || self.uses.consumer.get(r as usize) != Some(&user)
            || !self.vals.contains_key(&r)
            || !self.needs_drop(self.ty_of(r))
            || self.moving.contains(&(user, r))
        {
            return false;
        }
        self.moving.push((user, r));
        true
    }

    /// `Drop [$l]` or `Drop [%v]` `i`: releases the place's value and
    /// zeroes it, so a later drop of it releases nothing. No pass writes a
    /// `Drop` of a part of a place.
    pub(super) fn own_drop(&mut self, i: u32) -> StageResult<()> {
        let word = self.b.data[i as usize][0];
        let reason = self.b.data[i as usize][1];
        if word & hd_tir::ir::place::BARE_LOCAL != 0 {
            let l = bare_local(self.b, word);
            // What a store overwrites in a cell is the value there, not
            // the cell (`hd_tir::own::elaborate`).
            if reason == hd_tir::own::OVERWRITTEN && self.is_cell(l.idx()) {
                let root = hd_tir::ir::PlaceRoot::Local(l);
                return self.drop_part(&hd_tir::ir::Place {
                    root,
                    proj: Vec::new(),
                });
            }
            // Nothing reads the local after an exit's drop, and a store
            // writes it after an overwrite's.
            if reason == hd_tir::own::EXIT_DROP || reason == hd_tir::own::OVERWRITTEN {
                return self.release_exit(l);
            }
            return self.release_local(l);
        }
        // A part of a local or a value (`hd_tir::own::elaborate`).
        if let Some(p) = self.b.decode_place(word).filter(|p| !p.proj.is_empty()) {
            return self.drop_part(&p);
        }
        // ruled out: own::insert writes only [ROOT_VALUE, instruction] records
        // for non-local Drops; moves leave that whole root Drop in place.
        let value = self.b.record(word)[1];
        // A frame environment's value counts nothing: its zero count word
        // makes the release a test that never passes (`sub_flags::FRAME_ENV`).
        let v = value as usize;
        let frame_object = match self.b.tags.get(v) {
            Some(Tag::Closure) => self
                .b
                .sub_flags
                .get(self.b.data[v][0] as usize)
                .is_some_and(|f| f & hd_tir::ir::sub_flags::FRAME_ENV != 0),
            Some(Tag::Coerce) => self.frame_object_made(v),
            _ => false,
        };
        if frame_object {
            return Ok(());
        }
        if self.counting && self.own_drop_rest(i, value)? {
            return Ok(());
        }
        self.release_value(value)
    }

    /// A `Drop` of a part of a local or a value (`hd_tir::own::elaborate`):
    /// the part's values, where the root's locals hold them or loaded from
    /// where it lies in memory (a local kept by address, a cell, what a
    /// `Deref` at the place's start reaches), while the enum on its path
    /// holds each variant it names.
    fn drop_part(&mut self, p: &hd_tir::ir::Place) -> StageResult<()> {
        use crate::layout::{Disc, Is, LeafOps as _};
        use hd_tir::ir::{PlaceRoot, Proj};
        let root = match p.root {
            PlaceRoot::Local(l) => Some(l),
            _ => None,
        };
        // A borrowed local's value is its lender's; what it refers to is
        // not, nor what a cell it shares holds (a capture's), which each
        // sharer that overwrites it releases.
        let deref = p.proj.first() == Some(&Proj::Deref);
        let lent = |l: hd_base::LocalId| {
            (self.borrowed.contains(&l.idx()) || self.loan_locals.contains_key(&l.idx()))
                && !self.is_cell(l.idx())
        };
        if !deref && root.is_some_and(lent) {
            return Ok(());
        }
        let (t, proj, base, ls) = match root {
            Some(l) if deref => {
                let TyData::Ref { inner, .. } = self.pool().get(self.b.local_ty[l.idx()]) else {
                    return Err(hd_base::NotImplemented::bug(
                        hd_base::Stage::Emit,
                        "a cell's release through no reference",
                    ));
                };
                (
                    inner,
                    &p.proj[1..],
                    // The reference's address: its local's first value.
                    Some(self.cell_of(l)?),
                    None,
                )
            }
            Some(l) if self.is_cell(l.idx()) => (
                self.b.local_ty[l.idx()],
                &p.proj[..],
                Some(self.cell_of(l)?),
                None,
            ),
            Some(l) if let Some(&(at, off, _)) = self.mem_locals.get(&l.idx()) => {
                let base = self.f.local(Val::I32);
                super::indirect::address(&mut self.f, at, off);
                self.f.set(base);
                (self.b.local_ty[l.idx()], &p.proj[..], Some(base), None)
            }
            _ => match self.root_locals(p)? {
                Some((t, ls)) => (t, &p.proj[..], None, Some(ls)),
                None => return Ok(()),
            },
        };
        let leaves = match base {
            Some(_) => crate::layout::mem(self.pool(), self.env(), t)?.leaves,
            None => Vec::new(),
        };
        crate::work::moved_paths(1);
        let mut ls = ls.unwrap_or_else(|| vec![NONE; leaves.len()]);
        // Each leaf in memory loads where it is first read.
        let mut get = |em: &mut Self, k: usize| {
            if let (Some(base), NONE) = (base, ls[k]) {
                ls[k] = em.f.local(leaves[k].val);
                em.f.get(base);
                em.f.op(leaves[k].load(0));
                em.f.set(ls[k]);
            }
            ls[k]
        };
        let part = super::required(
            crate::layout::facts::place_part(self.pool(), self.env(), t, proj)?,
            "ruled out: own::elaborate opens only fields and variants laid out in place",
        );
        let mut open = 0;
        for (d, step) in proj.iter().enumerate() {
            let Proj::Variant(v) = *step else { continue };
            let outer = super::required(
                crate::layout::facts::place_part(self.pool(), self.env(), t, &proj[..d])?,
                "ruled out: a variant's enum lies in place as its payload does",
            );
            let s = crate::layout::strip_newtype(self.pool(), self.env(), outer.ty);
            let disc = crate::layout::flat(self.pool(), self.env(), s)?.map(|f| f.disc);
            let is = match disc {
                Some(Disc::Cell(c)) => c.enc.is(v),
                Some(Disc::One(w)) if w != v => Is::Never,
                _ => continue,
            };
            if matches!(is, Is::Never) {
                (0..open).for_each(|_| self.f.op(I::End));
                return Ok(());
            }
            let Some(Disc::Cell(c)) = disc else { continue };
            let x = get(self, outer.slots[c.value as usize]);
            self.f.get(x);
            for op in crate::layout::IsOps::ops(is) {
                self.f.op(op);
            }
            self.f.op(I::If(BlockType::Empty));
            open += 1;
        }
        // A part whose release runs where it lives takes its address.
        let counted = crate::rt::counted_of(self.input, self.m, part.ty)?;
        match (base, &counted, part.slots.first()) {
            (Some(c), crate::rt::Counted::Shims(s), Some(&k)) if s.release_at => {
                let off = leaves[k].offset - counted.first_offset();
                let at = |f: &mut crate::module::Func| {
                    f.get(c);
                    if off != 0 {
                        f.u32(off);
                        f.op(I::I32Add);
                    }
                };
                counted.emit_at(&mut self.f, self.m, &at, &|_, _| {}, false);
            }
            _ => {
                let values: Vec<u32> = part.slots.iter().map(|&k| get(self, k)).collect();
                self.release_locals(&values, part.ty)?;
            }
        }
        (0..open).for_each(|_| self.f.op(I::End));
        Ok(())
    }

    /// Pushes `CellFlag` of the place word `word`: its node's drop slot, in
    /// the cell or memory its root reaches (`hd_tir::own::elaborate`).
    pub(super) fn cell_flag(&mut self, word: u32) -> StageResult<()> {
        let p = self.b.decode_place(word).ok_or_else(|| {
            hd_base::NotImplemented::bug(hd_base::Stage::Emit, "a cell flag of no place")
        })?;
        let hd_tir::ir::PlaceRoot::Local(l) = p.root else {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a cell flag of no local",
            ));
        };
        let (c, deref) = (
            self.local(l.raw())?[0],
            p.proj.first() == Some(&hd_tir::ir::Proj::Deref),
        );
        let t = match self.pool().get(self.b.local_ty[l.idx()]) {
            TyData::Ref { inner, .. } if deref => inner,
            _ => self.b.local_ty[l.idx()],
        };
        let slot = self
            .cell_layout(t)
            .and_then(|cell| cell.slot(&p.proj[usize::from(deref)..]));
        let slot = slot.ok_or_else(|| {
            hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a cell flag of a node with no drop slot",
            )
        })?;
        self.f.get(c);
        self.f.op(I::I32Load(crate::module::mem(
            crate::module::HEAP,
            u64::from(slot),
            2,
        )));
        Ok(())
    }

    /// `LoanEnd` `i`: the holder's reference counts nothing, so only its
    /// locals go, as they do at a `Drop`, and no stale address is left for
    /// a later round or an unwind to test.
    pub(super) fn own_loan_end(&mut self, i: u32) {
        let p = self.b.view(self.b.data[i as usize][0]);
        let (t, ls) = match p.root {
            hd_tir::ir::Root::Local(l) if !self.borrowed.contains(&(l as usize)) => {
                (self.b.local_ty[l as usize], self.locals.get(&(l as usize)))
            }
            hd_tir::ir::Root::Value(v) => (self.ty(v), self.vals.get(&v)),
            _ => return,
        };
        if !self.needs_drop(t) {
            return;
        }
        for l in ls.cloned().unwrap_or_default() {
            self.f.zero(l);
        }
    }

    /// `IsUnique` `i`: the list's or map's buffer made the place's own
    /// (`rt:list_unique`, `rt:map_unique`), and stored there.
    pub(super) fn own_unique(&mut self, i: u32) -> StageResult<()> {
        use hd_tir::ir::unique_word::{
            CARRIED, DEFERRED_CACHE, DEFERRED_INIT, FRESH, HOISTED, REPEAT,
        };
        match self.b.data[i as usize][1] {
            // Of a buffer nothing else can hold, or one an earlier proof
            // left unique: no check.
            FRESH | REPEAT => return Ok(()),
            // Where it stands, unless a check of its place word ran: the
            // last hoisted one's guard set their flag, or a carried one.
            CARRIED => {
                let word = self.b.data[i as usize][0];
                // ruled out: a carried check names its own word.
                let flag = self
                    .carried_flag(word)
                    .unwrap_or_else(|| self.f.local(Val::I32));
                self.f.get(flag);
                self.f.op(I::I32Eqz);
                self.f.op(I::If(BlockType::Empty));
                let was = self.f.reason;
                self.f.reason = hd_tir::own::reason(self.b, i as usize);
                self.unique_at(i)?;
                self.f.reason = was;
                self.f.i32(1);
                self.f.set(flag);
                self.f.op(I::End);
                return Ok(());
            }
            // It runs at the loop that follows (`Em::hoisted_uniques`).
            HOISTED | DEFERRED_INIT | DEFERRED_CACHE => {
                self.hoisted.push(i);
                return Ok(());
            }
            _ => {}
        }
        let h = self.unique_at(i)?;
        self.walked = self.read_after(i).map(|r| (r, h));
        let blk = self.topo.blk[i as usize];
        self.walked_store = (blk != NONE)
            .then(|| {
                self.b
                    .record(self.b.data[blk as usize][0])
                    .get(self.topo.pos[i as usize] as usize + 1)
                    .copied()
            })
            .flatten()
            .filter(|&s| self.b.tags[s as usize] == Tag::Store)
            .and_then(|s| {
                let p = self.b.decode_place(self.b.data[s as usize][0])?;
                let header = self.b.decode_place(self.b.data[i as usize][0])?;
                let at = p
                    .proj
                    .iter()
                    .position(|step| matches!(step, hd_tir::ir::Proj::Elem(_)))?;
                (p.root == header.root && p.proj[..at] == header.proj[..]).then_some((s, at, h))
            });
        Ok(())
    }

    /// The uniqueness check of `IsUnique` `i`'s place, which stores the
    /// buffer it leaves there, and the local that holds that buffer.
    pub(super) fn unique_at(&mut self, i: u32) -> StageResult<u32> {
        let word = self.b.data[i as usize][0];
        let deferred = (self.b.data[i as usize][1] == hd_tir::ir::unique_word::DEFERRED)
            .then(|| self.deferred_uniques.get(&word).copied())
            .flatten();
        let cached = deferred.filter(|&(_, cache)| cache);
        if let Some((flag, _)) = cached {
            self.f.get(flag);
            self.f.op(I::I32Eqz);
            self.f.op(I::If(BlockType::Empty));
        }
        let (h, t, at) = self.place_header(word)?;
        if let Some((flag, false)) = deferred {
            self.f.get(flag);
            self.f.op(I::I32Eqz);
            self.f.op(I::If(BlockType::Empty));
        }
        self.f.get(h);
        let start = self.f.body.len();
        if self.cx().is_map(t) {
            let (_, _, e) = self.entry(t)?;
            self.f.helper(Helper::MapUnique { entry: e });
        } else {
            let (_, e) = self.elem(t)?;
            self.f.helper(Helper::ListUnique { elem: e });
        }
        if self.f.origins.is_some() {
            let subject = crate::views::count_subject(self.pool(), self.env(), t);
            self.f.note_count(
                start,
                u32::try_from(self.b.anchor_len()).expect("TIR instructions"),
                crate::views::CountAction::Unique,
                &subject,
                hd_tir::own::reason(self.b, i as usize),
            );
        }
        self.f.set(h);
        // Collection places are physical slots. Install the returned
        // header at the same address, transferring its existing count.
        if let Some(at) = at {
            self.put_at(&at, h);
        } else {
            self.put_buffer(word, h)?;
        }
        if let Some((flag, cache)) = deferred {
            if cache {
                // Runtime object payloads are 8-aligned. Keep the successful
                // header and its validity bit in one loop-carried local;
                // even a null header has the initialized encoding 1.
                self.f.get(h);
                self.f.i32(1);
                self.f.op(I::I32Or);
            } else {
                self.f.i32(1);
            }
            self.f.set(flag);
            self.f.op(I::End);
        }
        if let Some((flag, _)) = cached {
            let header = self.f.local(Val::I32);
            self.f.get(flag);
            self.f.i32(-2);
            self.f.op(I::I32And);
            self.f.set(header);
            Ok(header)
        } else {
            Ok(h)
        }
    }

    /// The `copy` or `borrow` read of `IsUnique` `i`'s place, through a
    /// step, that stands right after it in its block: the change's operand, which takes the buffer the
    /// check left ([`Em::read_walked`]).
    fn read_after(&self, i: u32) -> Option<u32> {
        use hd_tir::ir::ReadMode::{Borrow, Copy};
        let blk = *self.topo.blk.get(i as usize).filter(|&&blk| blk != NONE)?;
        let pos = self.topo.pos[i as usize];
        let r = *self
            .rec(self.b.data[blk as usize][0])
            .get(pos as usize + 1)?;
        let [a, mode] = self.b.data[r as usize];
        let read =
            self.b.tags[r as usize] == Tag::Read && [Copy as u32, Borrow as u32].contains(&mode);
        let place = self
            .b
            .decode_place(a)
            .filter(|p| read && !p.proj.is_empty())?;
        (Some(place) == self.b.decode_place(self.b.data[i as usize][0])).then_some(r)
    }

    /// `Read` `i` of the place whose buffer the `IsUnique` right before it
    /// left in local `h`: one walk for both.
    pub(super) fn read_walked(&mut self, i: u32, h: u32) -> StageResult<()> {
        self.f.get(h);
        self.store(i)
    }

    /// `Read [$l]` `i` of an owned body, as its mode says: a copy takes a
    /// count of its own; a move takes the local's and empties it; a
    /// borrow takes none and is no place's to release. The passes decide
    /// every read's mode (`verify_owned`, "decided"), so a read that is
    /// neither a move nor a borrow is a copy.
    pub(super) fn own_local_read(&mut self, i: u32, l: hd_base::LocalId) -> StageResult<()> {
        use hd_tir::ir::ReadMode;
        let mode = ReadMode::from_u32(self.b.data[i as usize][1]);
        // A move forwards an owned local view's count, whether its storage
        // is a Wasm local or a cell. lower_body_refs can retag the read as
        // a local reference while keeping its storage type counted.
        if mode == Some(ReadMode::Move)
            && (self.owned_locals.contains(&l.idx())
                || ((self.local_ref(self.ty(i)) || self.fat_local_ref(self.ty(i)))
                    && self.counted(self.b.local_ty[l.idx()])))
        {
            self.owned_refs.insert(i);
        }
        if self.is_cell(l.idx()) {
            // A last whole-value read moves the payload out and ends the
            // cell, and a last reference takes the cell's count
            // (`docs/compiler/tir-v2.md`, "Move" rule 4): the same loads.
            return self.cell_get(i, l);
        }
        let ls = self.local(l.raw())?;
        // A borrow read only by parts (`drop_flags::part_read_only`) is
        // the local's own locals: its place stays while it lives, and
        // nothing zeroes it, so each part read names the local's words
        // ([`Em::names_part`]), as rustc's SROA and `CopyProp` read
        // `_1.0` for `_2 = copy _1; _3 = copy (_2.0)`. A by-value count
        // shim's parameter is one: a copy cost O(its values) (#2403).
        if mode == Some(ReadMode::Borrow)
            && self.susp.is_none()
            && self.uses.part_read_only[i as usize]
            && !self.vals.contains_key(&i)
            && !self.input_transferred.contains_key(&i)
        {
            self.vals.insert(i, ls);
            return Ok(());
        }
        for x in &ls {
            self.f.get(*x);
        }
        // A move's `Empty` zeroes the local (`Em::empty_place`).
        self.store(i)
    }
}

/// Where a value being counted lies: its Wasm locals, or memory at local
/// `at` plus `base` bytes, laid out there as `leaves` (a `Dst::Mem`). A
/// count of one in memory reads only what it counts, where it lies.
#[derive(Clone, Copy)]
pub(super) enum Lies<'a> {
    Locals(&'a [u32]),
    Mem(u32, u32, &'a [crate::layout::Leaf]),
}

impl Lies<'_> {
    /// Pushes the value's `k`th value.
    fn push(self, f: &mut crate::module::Func, k: u32) {
        use crate::layout::LeafOps as _;
        match self {
            Lies::Locals(ls) => f.get(ls[k as usize]),
            Lies::Mem(at, base, leaves) => {
                f.get(at);
                f.op(leaves[k as usize].load(base));
            }
        }
    }
}
