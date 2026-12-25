//! The driver's answers to the optimizer's stage ([`crate::opt_stage`]):
//! what the build knows of a type, an item and a callee, one answer for all
//! of each, and the checked bodies the inliner copies
//! (`selfhost/src/program/facts.hd` and `build.hd` read them).
//!
//! Every answer is a function of the program alone, never of a summary the
//! walk is still making, so an instance may keep it. One that reads a
//! checked body notes that body, by which a later build knows when to build
//! what used it again.

use super::own::{Traversal, note_reads, reading, room_bytes};
use super::own_answers::tri;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, PathId};
use hd_iface::ItemData;
use hd_intern::PathKind;
use hd_mono::ProgramEnv;
use hd_mono::facts::SourceEnv;
use hd_mono::layout::LayoutEnv as _;
use hd_opt::inline::InlineHint;
use hd_structure::GeneratedBody;
use hd_tir::inline::Chosen;
use hd_tir::ir::{Body, Callee, ChoiceKind, NONE};
use hd_tir::own::OwnCx;
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{Ty, TyList};

use super::Env;
use super::opt_stage::Message;

/// One word, a bit for each of `bits` in order.
pub(super) fn flags(bits: &[bool]) -> u32 {
    (bits.iter().enumerate()).fold(0, |all, (k, &on)| all | (u32::from(on) << k))
}

/// Writes whether there is a `value`, and gives it back.
pub(super) fn opt<T>(value: Option<T>, w: &mut Writer) -> Option<T> {
    w.u8(u8::from(value.is_some()));
    value
}

/// The bytes a request's hexadecimal digits spell.
fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return None;
    };
    (pairs.iter())
        .map(|&[high, low]| Some(digit(high)? * 16 + digit(low)?))
        .collect()
}

/// A callee, as `Build.callee_words` writes one.
pub(super) fn read_callee(r: &mut Reader<'_>, t: &Tables) -> Option<Callee> {
    if r.u32() == 0 {
        return Some(Callee::Item {
            def: t.def(r.u32())?,
            targs: t.list(r.u32())?,
        });
    }
    let trait_ = t.def(r.u32())?;
    let method = t.def(r.u32())?;
    let self_ty = t.ty(r.u32())?;
    let targs = t.list(r.u32())?;
    let kind = match r.u32() {
        0 => ChoiceKind::Impl,
        1 => ChoiceKind::Bound,
        2 => ChoiceKind::TraitValue,
        3 => ChoiceKind::Builtin,
        _ => return None,
    };
    let value = r.u32();
    let value = if matches!(kind, ChoiceKind::Impl | ChoiceKind::TraitValue) {
        t.def_or_none(value)?.raw()
    } else {
        value
    };
    Some(Callee::TraitMethod {
        trait_,
        method,
        self_ty,
        targs,
        choice: (kind, value),
    })
}

/// The words [`read_callee`] reads, in `tables`; `None` when a type of it has
/// no wire form.
pub(super) fn callee_words(tables: &mut TableWriter<'_>, callee: &Callee) -> Option<Vec<u32>> {
    Some(match *callee {
        Callee::Item { def, targs } => vec![0, row_of(tables, def), tables.list(targs).ok()?],
        Callee::TraitMethod {
            trait_,
            method,
            self_ty,
            targs,
            choice: (kind, value),
        } => {
            let (kind, value) = match kind {
                ChoiceKind::Impl => (0, row_of(tables, DefId::from_raw(value))),
                ChoiceKind::Bound => (1, value),
                ChoiceKind::TraitValue => (2, row_of(tables, DefId::from_raw(value))),
                ChoiceKind::Builtin => (3, value),
            };
            vec![
                1,
                row_of(tables, trait_),
                row_of(tables, method),
                tables.ty(self_ty).ok()?,
                tables.list(targs).ok()?,
                kind,
                value,
            ]
        }
    })
}

impl Env<'_> {
    /// Tables, then item `def`'s row.
    fn write_def(&self, def: DefId, w: &mut Message<'_>) {
        let mut tables = self.blank(w);
        let row = row_of(&mut tables, def);
        w.tell(tables.finish());
        w.u32(row);
    }

    /// Tables, then `ty`'s row; `None` for a type with no wire form.
    pub(super) fn write_ty(&self, ty: Ty, w: &mut Message<'_>) -> Option<()> {
        let mut tables = self.blank(w);
        let row = tables.ty(ty).ok()?;
        w.tell(tables.finish());
        w.u32(row);
        Some(())
    }

    /// Tables, then `args`' row.
    pub(super) fn write_list(&self, args: TyList, w: &mut Message<'_>) -> Option<()> {
        let mut tables = self.blank(w);
        let row = tables.list(args).ok()?;
        w.tell(tables.finish());
        w.u32(row);
        Some(())
    }

    /// Whether a trait value's table holds `method` of `trait_`, as code that
    /// every call of it runs.
    fn fits_slot(&self, trait_: DefId, method: DefId) -> bool {
        self.trait_method_dispatches(trait_, method)
            && (self.sig(method)).is_none_or(|sig| sig.generics.is_empty())
    }

    /// Whether each type parameter of an item's own has a lifetime that its
    /// values outlive.
    fn bounded_by_lifetimes(&self, sig: &hd_iface::FnSig) -> Vec<bool> {
        let pool = self.run.pool.types();
        let everywhere = |bound: &Ty| {
            pool.trait_value(*bound)
                .is_some_and(|(def, _)| def == self.run.known.static_bound)
        };
        (sig.generics.iter())
            .map(|g| g.outlives != 0 || g.bounds.iter().any(everywhere))
            .collect()
    }

    /// Tables, then an instance's item and arguments.
    pub(super) fn write_node(
        &self,
        (def, args): (DefId, TyList),
        w: &mut Message<'_>,
    ) -> Option<()> {
        let mut tables = self.blank(w);
        let row = tables.def(def);
        let list = tables.list(args).ok()?;
        w.tell(tables.finish());
        w.u32(row);
        w.u32(list);
        Some(())
    }

    /// Whether there is a body, then its hash and wire form.
    fn write_code(&self, code: Option<(&Body, Hash128)>, w: &mut Message<'_>) -> Option<()> {
        if let Some((body, hash)) = opt(code, w) {
            w.hash(hash);
            self.tell_body(body, w).ok()?;
        }
        Some(())
    }

    /// What the stage knows by name (`pkg.program.facts.read_known`).
    /// `None` when a type of it has no wire form.
    pub(super) fn known_names(&self, w: &mut Message<'_>) -> Option<()> {
        let known = &self.run.known;
        let mut tables = self.blank(w);
        let (into_iter, next) = self.list_iteration();
        let [from_fn, from_list, push, with_capacity] = self.vector_constructors();
        let defs = [
            known.copy,
            known.clone,
            known.structure,
            self.index_method(),
            into_iter,
            next,
            self.source_trait(),
            self.describer_trait(),
            self.walker_trait(),
            self.walker_data_variant(),
            self.walker_data_member(),
            known.buffer,
            known.field,
            known.variant_record,
            known.ptr,
            known.suspend,
            known.simd,
            known.mask,
            known.any,
            known.inspectable,
            known.list,
            from_fn,
            from_list,
            push,
            with_capacity,
        ];
        let mut words: Vec<u32> = defs.iter().map(|&d| row_of(&mut tables, d)).collect();
        // A generated handle's quiet closures (`hd_structure`).
        words.insert(14, self.field_place(known.field, "hd_get"));
        words.insert(15, self.field_place(known.variant_record, "hd_holds"));
        words.push(self.field_place(known.list, "len"));
        let room = room_bytes(self.run.pool.target());
        // Two words, the low one first, as the wire form writes a `u64`.
        words.extend([(room & 0xffff_ffff) as u32, (room >> 32) as u32]);
        for ty in [self.fact_items_type(), self.fact_value_type()] {
            words.push(match ty {
                Some(ty) => tables.ty(ty).ok()?,
                None => NONE,
            });
        }
        let forwards = if let Some(b) = self.fact_builder() {
            words.push(row_of(&mut tables, b.start));
            words.push(row_of(&mut tables, b.push));
            self.fact_start_forwards()
        } else {
            words.extend([NONE, NONE]);
            std::sync::Arc::new([])
        };
        let forwards = (forwards.iter())
            .map(|&(def, args)| Some([tables.def(def), tables.list(args).ok()?]))
            .collect::<Option<Vec<_>>>()?;
        w.tell(tables.finish());
        for word in words {
            w.u32(word);
        }
        w.len_of(&forwards);
        for word in forwards.into_iter().flatten() {
            w.u32(word);
        }
        Some(())
    }

    /// `Simd::from_fn` and `Simd::from_list`, then the list literal
    /// protocol's `literal_push` and `literal_with_capacity`: no items in a
    /// program without `std.simd`.
    fn vector_constructors(&self) -> [DefId; 4] {
        let names = self.run.names();
        if self.p.items.get(names.known.simd).is_none() {
            return [DefId::NONE; 4];
        }
        let owner = names.member(
            DefId::from_raw(names.module(hd_iface::known::SIMD_MODULE).raw()),
            PathKind::Impl,
            "impl[T < Lane, N < const usize] Simd[T, N]",
        );
        let made = |name| names.member(owner, PathKind::Member, name);
        let list = &names.known.boundary;
        [
            made("from_fn"),
            made("from_list"),
            list.push,
            list.list_with_capacity,
        ]
    }

    /// The answer to a request of the stage, a kind and the hexadecimal of
    /// its tables and words; `None` for one that does not read, which the
    /// stage takes as an answer that does not.
    ///
    /// Cost: the answer's own query and the wire form of what it names. A
    /// kept answer is asked for once in an instance's life.
    pub(super) fn opt_answer(&self, request: &str, told: &mut Told) -> Option<Vec<u8>> {
        let (kind, words) = request.split_once(' ')?;
        let bytes = unhex(words)?;
        let r = &mut Reader::new(&bytes);
        let t = self.read_told(r, told)?;
        let had = told.types().len();
        let mut w = Message::new(told);
        if self.answer(kind, r, &t, &mut w).is_none() || !r.ok() {
            // The stage reads none of it.
            told.forget(had);
            return None;
        }
        Some(w.finish())
    }

    /// Writes [`Self::opt_answer`]'s words.
    fn answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "item" => self.item_facts(r, t, w)?,
            // Whether a type parameter, a projection or an opaque result
            // copies, by the bounds written for it.
            "copies" => w.u8(tri(OwnCx::copies(self, t.ty(r.u32())?))),
            "call" => self.call_facts(&read_callee(r, t)?, w)?,
            "guards" => w.u8(u8::from(self.returns_guard(t.def(r.u32())?))),
            "lends" => {
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                let open = (self.run.pool.list_items(node.1).iter()).any(|&t| self.is_open(t));
                w.u64(if open { 0 } else { self.declared_lends(node) });
            }
            "retained" => {
                w.u32(u32::try_from(self.retained_call_cost(&read_callee(r, t)?)).ok()?);
            }
            "summaries" | "summarized" => self.effect_answer(kind, r, t, w)?,
            "close" | "reveal" | "choice" | "directory" => {
                self.type_answer(kind, r, t, w)?;
            }
            "body" | "sole_caller" | "lifted_args" | "lifted" | "once" | "init" | "constant"
            | "factory" | "closure" | "closure_shares" => self.body_answer(kind, r, t, w)?,
            "member" | "supplied" | "counted_build" | "template" => {
                self.structure_answer(kind, r, t, w)?;
            }
            _ => self.own_summary_answer(kind, r, t, w)?,
        }
        Some(())
    }

    /// The records of the items a question names, over one set of tables
    /// (`pkg.program.facts.read_items`).
    fn item_facts(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        let mut tables = self.blank(w);
        let mut out = Writer::default();
        for _ in 0..r.count() {
            self.declaration(t.def(r.u32())?, &mut tables, &mut out)?;
        }
        w.tell(tables.finish());
        w.bytes.extend(out.bytes);
        Some(())
    }

    /// One item's record: its declaration, its signature and its data.
    fn declaration(&self, def: DefId, tables: &mut TableWriter<'_>, w: &mut Writer) -> Option<()> {
        let item = self.p.items.get(def);
        let data = |d: DefId| self.p.items.get(d).map(|i| &i.data);
        if item.is_none() {
            // A default's signature is its checked body's.
            note_reads(&[def]);
        }
        let owner = self.generics_owner(def);
        let up = self.parent(owner);
        let in_impl = up.is_some_and(|(up, _)| self.impl_head(up).is_some());
        let generated = hd_structure::generated_body(&self.run.names(), def);
        let trait_method_owner = match data(def) {
            Some(ItemData::Method { owner, .. })
                if matches!(data(*owner), Some(ItemData::Trait(_))) =>
            {
                Some(*owner)
            }
            _ => None,
        };
        let signature = self.signature(def);
        let of_signature =
            |on: fn(&(Vec<Ty>, bool, bool)) -> bool| signature.as_ref().is_some_and(on);
        let attrs = item.and_then(hd_iface::Item::fn_attrs);
        let reads = ProgramEnv::builtin_reads(self, def);
        let rows = self.generic_rows(owner);
        w.u32(flags(&[
            self.facts_factory(def),
            self.reads_fact(def),
            self.frees(def),
            self.generated_structure_handle(def).is_some(),
            self.list_is_empty(def),
            self.generated_structure_walk(def),
            generated == Some(GeneratedBody::Build),
            generated == Some(GeneratedBody::Describe),
            self.derived_method(def),
            self.cold_item(def),
            self.fresh_allocator(def),
            trait_method_owner.is_some(),
            signature.is_some(),
            ProgramEnv::suspends(self, def),
            of_signature(|s| s.2),
            rows.contains(&true),
            in_impl,
            self.sig(def).is_some(),
            attrs.is_some_and(hd_iface::FnAttrs::takes_site),
            OwnCx::has_requirement_row(self, def),
            item.and_then(|i| i.value_attrs())
                .is_some_and(|a| a.not_copy),
            self.has_drop(def),
            self.run.known.is_fact_lookup(def),
            reads.is_some(),
            ProgramEnv::has_body(self, def),
            self.is_derived_newtype_impl(def),
            trait_method_owner.is_some_and(|owner| self.fits_slot(owner, def)),
        ]));
        if let Some(name) = opt(ProgramEnv::intrinsic(self, def), w) {
            w.str(&name);
            let (kind, of) = match hd_iface::intrinsics::lowering(&name) {
                None | Some(hd_iface::intrinsics::Lowering::Plain) => (0, 0),
                Some(hd_iface::intrinsics::Lowering::Body) => (1, 0),
                Some(hd_iface::intrinsics::Lowering::Host) => (2, 0),
                Some(hd_iface::intrinsics::Lowering::Raw(mask)) => (3, mask),
                Some(hd_iface::intrinsics::Lowering::Reference(mask)) => (4, mask),
                Some(hd_iface::intrinsics::Lowering::View(parameter)) => (5, parameter),
            };
            w.u8(kind);
            w.u8(of);
        }
        w.u8(match self.inline_hint(def) {
            InlineHint::Default => 0,
            InlineHint::Auto => 1,
            InlineHint::Always => 2,
            // ruled out: a declaration never says these two; the inliner
            // decides them for a call.
            InlineHint::Shared | InlineHint::Single(_) | InlineHint::Never => 3,
        });
        let arity = |(up, _)| if in_impl { 0 } else { self.trait_arity(up) };
        let counts = [
            self.trait_arity(def),
            up.map_or(0, |(_, count)| count),
            up.map_or(0, arity),
        ];
        for n in counts {
            w.u32(u32::try_from(n).ok()?);
        }
        w.u32(tables.def(owner));
        w.u32(up.map_or(NONE, |(up, _)| tables.def(up)));
        if rows.contains(&true) {
            w.len_of(&rows);
            for row in rows {
                w.u8(u8::from(row));
            }
        }
        if let Some(reads) = reads {
            w.u64(reads);
        }
        w.u32(match Env::result(self, def) {
            Some(ty) => tables.ty(ty).ok()?,
            None => NONE,
        });
        let sig = self.sig(def);
        let row = match sig {
            Some(sig) => {
                let row = self.run.pool.intern_ty(&hd_types::TyData::Row(sig.row));
                tables.ty(row).ok()?
            }
            None => NONE,
        };
        let mut rows = |types: &mut dyn ExactSizeIterator<Item = Ty>, w: &mut Writer| {
            w.u32(u32::try_from(types.len()).ok()?);
            for ty in types {
                w.u32(tables.ty(ty).ok()?);
            }
            Some(())
        };
        let params = signature.map_or_default(|s| s.0);
        rows(&mut params.into_iter(), w)?;
        w.u32(row);
        let bounded = sig.map_or_default(|sig| self.bounded_by_lifetimes(sig));
        w.len_of(&bounded);
        for on in bounded {
            w.u8(u8::from(on));
        }
        let lifetimes = sig.map_or(&[][..], |sig| &sig.lifetimes);
        w.len_of(lifetimes);
        for &lifetime in lifetimes {
            w.u32(lifetime.into());
        }
        rows(
            &mut hd_types::solver::Declarations::supertraits(self, def)
                .iter()
                .copied(),
            w,
        )?;
        match data(def) {
            Some(ItemData::Struct(fields, _)) => {
                w.u8(1);
                rows(&mut fields.iter().map(|f| f.ty), w)?;
            }
            Some(ItemData::Enum {
                shared, variants, ..
            }) => {
                w.u8(2);
                rows(&mut shared.iter().map(|f| f.ty), w)?;
                w.len_of(variants);
                for v in variants {
                    rows(&mut v.fields.iter().map(|f| f.ty), w)?;
                }
            }
            Some(ItemData::Newtype(base, ..)) => {
                w.u8(3);
                w.u32(tables.ty(*base).ok()?);
            }
            Some(ItemData::Impl {
                self_ty,
                trait_args,
                ..
            }) => {
                w.u8(4);
                w.u32(tables.ty(*self_ty).ok()?);
                w.u32(tables.list(*trait_args).ok()?);
            }
            _ => w.u8(0),
        }
        Some(())
    }

    /// The place of the field `name` of `record`, or `NONE`.
    fn field_place(&self, record: DefId, name: &str) -> u32 {
        let names = self.run.names();
        let fields = match self.p.items.get(record).map(|i| &i.data) {
            Some(ItemData::Struct(fields, _)) => &fields[..],
            _ => &[],
        };
        (fields.iter())
            .position(|f| names.text(f.name) == name)
            .map_or(NONE, hd_tir::ir::u32_of)
    }

    /// The method that a trait call chosen as an impl runs, and the instance.
    fn call_facts(&self, callee: &Callee, w: &mut Message<'_>) -> Option<()> {
        let method = match *callee {
            Callee::TraitMethod {
                method,
                choice: (ChoiceKind::Impl, owner),
                ..
            } => self.impl_method(DefId::from_raw(owner), method),
            _ => None,
        };
        let mut tables = self.blank(w);
        let method = method.map_or(NONE, |def| tables.def(def));
        let target = match Env::impl_target(self, callee) {
            Some((def, args)) => Some([tables.def(def), tables.list(args).ok()?]),
            None => None,
        };
        w.tell(tables.finish());
        w.u32(method);
        for row in opt(target, w).into_iter().flatten() {
            w.u32(row);
        }
        Some(())
    }

    /// What the stages found of the instances' effects, which one stage
    /// tells the others (`pkg.program.effects`): the driver reads none of a
    /// summary but its digest ([`Env::effects_digest`]).
    fn effect_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let all = self.run.summaries.as_ref()?;
        for _ in 0..r.count() {
            let node = (t.def(r.u32())?, t.list(r.u32())?);
            if kind == "summarized" {
                let summary: super::own::EffectWords = std::array::from_fn(|_| r.u32());
                // The first is kept: a second says the same.
                all.effects_found(node, summary);
            } else if let Some(summary) = opt(all.effects_of(node), w) {
                for word in summary {
                    w.u32(word);
                }
            }
        }
        Some(())
    }

    /// The answers a type gives.
    fn type_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "close" => {
                let ty = hd_mono::close(&self.run.pool, self, t.ty(r.u32())?);
                if let Some(ty) = opt((ty != Ty::POISON).then_some(ty), w) {
                    self.write_ty(ty, w)?;
                }
            }
            "reveal" => {
                let ty = hd_mono::reveal(&self.run.pool, self, t.ty(r.u32())?);
                if let Some(ty) = opt(ty, w) {
                    self.write_ty(ty, w)?;
                }
            }
            "choice" => {
                let (trait_, self_ty) = (t.def(r.u32())?, t.ty(r.u32())?);
                match self.select_choice(trait_, self_ty, t.list(r.u32())?) {
                    None => w.u8(0),
                    Some(Chosen::Impl(def)) => {
                        w.u8(1);
                        self.write_def(def, w);
                    }
                    Some(Chosen::Builtin(word)) => {
                        w.u8(2);
                        w.u32(word);
                    }
                }
            }
            "directory" => {
                let (def, receiver) = (t.def(r.u32())?, t.ty(r.u32())?);
                let names = self.run.names();
                let on = (self.p.items.get(def))
                    .is_some_and(|i| self.directory_method(def, names.text(i.name), receiver));
                w.u8(u8::from(on));
            }
            _ => return None,
        }
        Some(())
    }

    /// The answers a checked body gives.
    fn body_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        if let "closure" | "closure_shares" = kind {
            let closure = t.ty(r.u32())?;
            if let hd_types::TyData::Closure { item, .. } = self.run.pool.get(closure) {
                note_reads(&[item]);
            }
            if kind == "closure_shares" {
                w.u8(u8::from(self.closure_shares(closure)));
                return Some(());
            }
            let code = self.closure_body(closure);
            self.write_code(code.as_ref().map(|(b, h, _)| (b, *h)), w)?;
            if let Some((.., shared)) = code {
                w.len_of(&shared);
                for on in shared {
                    w.u8(u8::from(on));
                }
            }
            return Some(());
        }
        let def = t.def(r.u32())?;
        if kind == "sole_caller" {
            self.write_def(self.sole_caller(def).unwrap_or(DefId::NONE), w);
            return Some(());
        }
        if kind == "once" {
            let args = t.list(r.u32())?;
            let (code, reads) = reading(|| self.once_body(def, args));
            // A body keeps its kind over every edit, so that it is no
            // factory reads nothing a build must check again.
            if code.is_some() || !self.has_other_kind(def) {
                note_reads(&reads);
            }
            return self.write_code(code.as_ref().map(|(b, h)| (&**b, *h)), w);
        }
        note_reads(&[def]);
        match kind {
            "body" => {
                let code = Env::checked_body(self, def);
                self.write_code(code.map(|(b, h)| (b, *h)), w)
            }
            "lifted_args" => {
                let args = t.list(r.u32())?;
                let (sub, first) = (r.u32(), r.u32());
                let (own, context) = (t.list(r.u32())?, t.list(r.u32())?);
                let made = [sub, first, own.0, context.0];
                if let Some(args) = opt(self.lifted_args(def, args, made), w) {
                    self.write_list(args, w)?;
                }
                Some(())
            }
            "lifted" => {
                let code = self.lifted_body(def, t.list(r.u32())?);
                self.write_code(code.as_ref().map(|(b, h)| (b, *h)), w)
            }
            "factory" => {
                let code = self.fact_origin_source(def, t.list(r.u32())?);
                self.write_code(code.as_ref().map(|b| (b, Hash128(0))), w)
            }
            "init" => {
                let code = self.init_source(def);
                self.write_code(code.map(|(b, h, _)| (&**b, *h)), w)
            }
            "constant" => {
                if let Some((init, value)) = opt(self.stored_constant(def), w) {
                    self.write_def(init, w);
                    w.u32(value);
                }
                Some(())
            }
            _ => None,
        }
    }

    /// The answers the structure generator gives.
    fn structure_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "member" => {
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                let family = self.supplied_walk_family(node).map(|family| (family, 0));
                let family = family.or_else(|| self.generated_handle(node));
                note_reads(&[node.0]);
                let code = (family.as_ref()).and_then(|(f, at)| Some((f.bodies.get(*at)?, f.hash)));
                self.write_code(code, w)?;
            }
            "supplied" => {
                let origin = t.def(r.u32())?;
                let found = self.supplied_traversal(origin, &read_callee(r, t)?);
                self.write_code(found.as_ref().map(|(b, h, ..)| (b, *h)), w)?;
                if let Some((.., args, kind)) = found {
                    self.write_list(args, w)?;
                    w.u8(match kind {
                        Traversal::Walk => 0,
                        Traversal::Build => 1,
                        Traversal::Describe => 2,
                    });
                }
            }
            "counted_build" => {
                let method = t.def(r.u32())?;
                let args = t.list(r.u32())?;
                let (cursor, sequential) = (r.u32(), r.u32() != 0);
                let subject = Some(r.u32()).filter(|&s| s != NONE);
                let body = self.counted_build(method, args, cursor, sequential, subject);
                self.write_code(body.as_ref().map(|b| (b, Hash128::default())), w)?;
            }
            "template" => {
                if let Some(node) = opt(self.private_template(&read_callee(r, t)?), w) {
                    self.write_node(node, w)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// `def`'s row, or [`NONE`] for no item.
fn row_of(tables: &mut TableWriter<'_>, def: DefId) -> u32 {
    if def == DefId::NONE {
        NONE
    } else {
        tables.path(PathId::from_raw(def.raw()))
    }
}
