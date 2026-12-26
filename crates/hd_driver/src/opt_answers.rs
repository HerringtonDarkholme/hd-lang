//! The driver's answers to the optimizer's stage ([`crate::opt_stage`]):
//! what the build knows of a type, an item and a callee, one answer for all
//! of each, and the checked bodies the inliner copies
//! (`selfhost/src/program/facts.hd` and `build.hd` read them).
//!
//! Every answer is a function of the program alone, never of a summary the
//! walk is still making, so an instance may keep it. One that reads a
//! checked body notes that body, by which a later build knows when to build
//! what used it again.

use super::own::supplied::GeneratedBody;
use super::own::{note_reads, room_bytes};
use super::own_answers::tri;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, PathId, SliceSort as _};
use hd_iface::ItemData;
use hd_intern::PathKind;
use hd_mono::ProgramEnv;
use hd_opt::inline::InlineHint;
use hd_tir::ir::{Body, Callee, ChoiceKind, NONE};
use hd_types::solver::{Declarations as _, OWN_TABLE, TuplePlans as _};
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
pub(super) fn unhex(text: &str) -> Option<Vec<u8>> {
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

/// A callee's words, as `pkg.program.sites.read_callee` reads them, in
/// `tables`; `None` when a type of it has no wire form.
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
    pub(super) fn write_def(&self, def: DefId, w: &mut Message<'_>) {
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
        // A generated handle's quiet closures (`pkg.structure.gen`).
        words.insert(14, self.field_place(known.field, "hd_get"));
        words.insert(15, self.field_place(known.variant_record, "hd_holds"));
        words.push(self.field_place(known.list, "len"));
        let room = room_bytes(self.run.pool.target());
        // Two words, the low one first, as the wire form writes a `u64`.
        words.extend([(room & 0xffff_ffff) as u32, (room >> 32) as u32]);
        for ty in [self.fact_items_type(), Some(self.fact_value_type())] {
            words.push(match ty {
                Some(ty) => tables.ty(ty).ok()?,
                None => NONE,
            });
        }
        let (start, push) = self.fact_builder();
        words.push(row_of(&mut tables, start));
        words.push(row_of(&mut tables, push));
        let sealed = self.sealed();
        for def in [
            sealed.any,
            sealed.any_val,
            sealed.any_ref,
            sealed.inspectable,
            sealed.tuple,
            sealed.fn_trait,
            sealed.fn_mut_trait,
            sealed.structure,
            sealed.union_type,
            sealed.static_bound,
            sealed.copy,
            sealed.clone,
            sealed.list,
            sealed.map,
            sealed.suspend,
            sealed.marker,
            sealed.send,
            sealed.sync,
            sealed.wire,
            sealed.remote,
            sealed.ptr,
        ] {
            words.push(row_of(&mut tables, def));
        }
        let (templates, _) = self.private_templates();
        words.push(u32::try_from(templates.len()).ok()?);
        for &(own, method, trait_) in templates {
            words.extend([own, method, trait_].map(|def| row_of(&mut tables, def)));
        }
        w.tell(tables.finish());
        for word in words {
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
            "record" => self.item_record(t.def(r.u32())?, w)?,
            // Whether a type parameter, a projection or an opaque result
            // copies, by the bounds written for it.
            "copies" => w.u8(tri(self.copies(t.ty(r.u32())?))),
            "guards" => w.u8(u8::from(self.returns_guard(t.def(r.u32())?))),
            "lends" => {
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                let open = (self.run.pool.list_items(node.1).iter()).any(|&t| self.is_open(t));
                w.u64(if open { 0 } else { self.declared_lends(node) });
            }
            "summaries" | "summarized" => self.effect_answer(kind, r, t, w)?,
            "impls" => self.impls_of(r, t, w)?,
            "plans" => self.plans_of(r, t, w)?,
            "body" | "sole_caller" | "constant" => self.body_answer(kind, r, t, w)?,
            "member" | "supplied" => {
                self.structure_answer(kind, r, t, w)?;
            }
            _ => return None,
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

    /// The declaration of `def` as its interface has it, with its
    /// documentation (`pkg.program.build.Build.record`): a byte, and when it
    /// is 1 tables and the record; then a count of documented members, each a
    /// path and its text.
    fn item_record(&self, def: DefId, w: &mut Message<'_>) -> Option<()> {
        let Some(item) = opt(self.p.items.get(def), w) else {
            return Some(());
        };
        let mut tables = self.blank(w);
        let mut out = Writer::default();
        hd_iface::put_item(&mut out, &mut tables, item).ok()?;
        w.tell(tables.finish());
        w.bytes.extend(out.bytes);
        w.len_of(&item.docs);
        for (path, text) in &item.docs {
            w.len_of(path);
            for name in path {
                w.str(name);
            }
            w.str(text);
        }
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
        let generated = self.generated_body(def);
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
            generated == Some(GeneratedBody::Handle),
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
            self.has_requirement_row(def),
            item.and_then(|i| i.value_attrs())
                .is_some_and(|a| a.not_copy),
            hd_mono::layout::LayoutEnv::has_drop(self, def),
            self.run.known.is_fact_lookup(def),
            reads.is_some(),
            ProgramEnv::has_body(self, def),
            self.is_derived_newtype_impl(def),
            trait_method_owner.is_some_and(|owner| self.fits_slot(owner, def)),
            self.sig(def).is_some_and(|s| s.receiver),
            // A private binding is no item.
            item.is_none_or(|i| matches!(i.data, ItemData::Binding(_)))
                && hd_wasm::runtime_item(&self.run.names().path(def)),
            self.has_unavailable_member(def),
            item.is_some_and(hd_iface::Item::excludes_auto_clone),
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
        w.len_of(&rows);
        if rows.contains(&true) {
            for row in rows {
                w.u8(u8::from(row));
            }
        }
        let consts = item.map_or(&[][..], |item| &item.generics);
        let constant = |g: &hd_iface::Generic| g.const_type.is_some();
        let consts = if consts.iter().any(constant) {
            consts
        } else {
            &[]
        };
        w.len_of(consts);
        for generic in consts {
            w.u8(u8::from(constant(generic)));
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
                trait_,
                self_ty,
                trait_args,
                ..
            }) => {
                w.u8(4);
                w.u32(row_of(tables, *trait_));
                w.u32(tables.ty(*self_ty).ok()?);
                w.u32(tables.list(*trait_args).ok()?);
                let methods = match data(*trait_) {
                    Some(ItemData::Trait(t)) => &t.methods[..],
                    _ => &[],
                };
                let own: Vec<(DefId, DefId)> = (methods.iter())
                    .filter_map(|&(_, m)| Some((m, self.impl_method(def, m)?)))
                    .collect();
                w.len_of(&own);
                for (method, own) in own {
                    w.u32(tables.def(method));
                    w.u32(tables.def(own));
                }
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

    /// Tables, then the implementations of each unit that declares one of the
    /// words' definitions (`pkg.program.choosing.Choosing.read_impls`): its
    /// number, the path of each of its modules, and its rows, each after how
    /// a goal finds it. For no words, the program's test implementations and
    /// each unit with a row that no goal's trait or type leads to. Cost:
    /// linear in those rows.
    fn impls_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        let mut units = Vec::new();
        let start = r.at_end();
        while !r.at_end() {
            let owner = self.run.owners().owner(&self.run.paths, t.def(r.u32())?);
            units.extend(owner);
        }
        if start {
            units.extend((self.run.table.units.iter()).map(|u| u.id).filter(|&id| {
                (self.run.unit_impls(id)).is_some_and(hd_types::lookup::UnitImpls::in_universe)
            }));
        }
        units.sort_stable_by_key(|u| u.idx());
        units.dedup();
        let names = self.run.names();
        let own = (start && !self.p.test_impls.def.is_empty()).then_some(&self.p.test_impls);
        self.rows(w, |rows| {
            rows.count(units.len() + usize::from(own.is_some()));
            if let Some(table) = own {
                rows.count(OWN_TABLE.raw() as usize);
                rows.count(0);
                rows.impls(table, |_| 0)?;
            }
            for id in units {
                rows.count(id.idx());
                let modules = &self.run.table.units[id.idx()].modules;
                rows.count(modules.len());
                for module in modules {
                    let path = names.module(&self.run.table.modules[module.idx()].path);
                    rows.def(DefId::from_raw(path.raw()));
                }
                let Some(impls) = self.run.unit_impls(id) else {
                    rows.count(0);
                    continue;
                };
                rows.impls(&impls.table, |row| {
                    let among = |rows: &[u32]| rows.binary_search(&row).is_ok();
                    if among(&impls.arg_impls) {
                        1
                    } else {
                        u8::from(among(&impls.unowned)) * 2
                    }
                })?;
            }
            Some(())
        })
    }

    /// Tables, then the plan of each tuple template of the words.
    fn plans_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        let mut plans = Vec::new();
        while !r.at_end() {
            plans.push(self.run.tuple_plan(t.def(r.u32())?));
        }
        self.rows(w, |rows| {
            plans.iter().try_for_each(|plan| rows.plan(plan.as_deref()))
        })
    }

    /// The answers an item's checked body gives, from which the stage makes
    /// every other (`pkg.program.made`).
    fn body_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let def = t.def(r.u32())?;
        if kind == "sole_caller" {
            self.write_def(self.sole_caller(def).unwrap_or(DefId::NONE), w);
            return Some(());
        }
        note_reads(&[def]);
        if kind == "body" {
            let code = Env::checked_body(self, def);
            return self.write_code(code.map(|(b, h)| (b, *h)), w);
        }
        self.write_def(self.constant_init(def).unwrap_or(DefId::NONE), w);
        Some(())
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
                let node = (t.def(r.u32())?, t.list(r.u32())?);
                let family = self.supplied_traversal(node);
                let code = family.as_ref().map(|(f, at)| (&f.bodies[*at], f.hash));
                self.write_code(code, w)?;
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
