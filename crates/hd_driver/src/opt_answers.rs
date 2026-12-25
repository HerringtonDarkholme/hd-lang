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
use hd_tir::own::full_copy::sink::Action;
use hd_tir::own::{CallMemory, OwnCx};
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

    /// Tables, then an instance's item and arguments.
    fn write_node(&self, (def, args): (DefId, TyList), w: &mut Message<'_>) -> Option<()> {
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
        words.push(self.list_len());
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
            "may_write" => {
                let callee = read_callee(r, t)?;
                let (writes, reads) = reading(|| self.declared_write(&callee));
                // Its declaration decides. A release build records the
                // declarations a body names; a dev build, the bodies.
                if !self.run.summarizes() {
                    note_reads(&reads);
                }
                w.u8(u8::from(writes));
            }
            "effects" => self.effect_facts(&read_callee(r, t)?, w),
            "stream" => {
                if let Some((action, through)) = opt(self.stream_summary(&read_callee(r, t)?), w) {
                    w.u8(u8::from(action == Action::Append));
                    w.u64(through);
                }
            }
            "close" | "reveal" | "choice" | "directory" => {
                self.type_answer(kind, r, t, w)?;
            }
            "body" | "sole_caller" | "lifted_args" | "lifted" | "once" | "init" | "constant"
            | "factory" | "closure" | "closure_shares" => self.body_answer(kind, r, t, w)?,
            "inert_handle" | "supplied" | "counted_build" | "template" => {
                self.structure_answer(kind, r, t, w)?;
            }
            _ => self.own_call_answer(kind, r, t, w)?,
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
        let trait_method = matches!(data(def), Some(ItemData::Method { owner, .. })
            if matches!(data(*owner), Some(ItemData::Trait(_))));
        let signature = self.signature(def);
        let of_signature =
            |on: fn(&(Vec<Ty>, bool, bool)) -> bool| signature.as_ref().is_some_and(on);
        let attrs = item.and_then(hd_iface::Item::fn_attrs);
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
            trait_method,
            signature.is_some(),
            ProgramEnv::suspends(self, def),
            of_signature(|s| s.2),
            self.generic_rows(owner).contains(&true),
            in_impl,
            self.sig(def).is_some(),
            attrs.is_some_and(hd_iface::FnAttrs::takes_site),
            OwnCx::has_requirement_row(self, def),
            item.and_then(|i| i.value_attrs())
                .is_some_and(|a| a.not_copy),
            self.has_drop(def),
        ]));
        if let Some(name) = opt(ProgramEnv::intrinsic(self, def), w) {
            w.str(&name);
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
        w.u32(match Env::result(self, def) {
            Some(ty) => tables.ty(ty).ok()?,
            None => NONE,
        });
        let mut rows = |types: &mut dyn ExactSizeIterator<Item = Ty>, w: &mut Writer| {
            w.u32(u32::try_from(types.len()).ok()?);
            for ty in types {
                w.u32(tables.ty(ty).ok()?);
            }
            Some(())
        };
        let params = signature.map_or_default(|s| s.0);
        rows(&mut params.into_iter(), w)?;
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

    /// The place of a list's length among its fields.
    fn list_len(&self) -> u32 {
        let names = self.run.names();
        let fields = match self.p.items.get(self.run.known.list).map(|i| &i.data) {
            Some(ItemData::Struct(fields, _)) => &fields[..],
            _ => &[],
        };
        (fields.iter())
            .position(|f| names.text(f.name) == "len")
            .map_or(NONE, hd_tir::ir::u32_of)
    }

    fn call_facts(&self, callee: &Callee, w: &mut Message<'_>) -> Option<()> {
        let (kind, k) = match self.call_memory(callee) {
            CallMemory::None => (0, 0),
            CallMemory::Allocate => (1, 0),
            CallMemory::Derive(k) => (2, k),
            CallMemory::Write(k) => (3, k),
            CallMemory::Load(k) => (4, k),
            CallMemory::Address(k) => (5, k),
        };
        w.u8(kind);
        w.u8(k);
        if let Some(node) = opt(Env::impl_target(self, callee), w) {
            self.write_node(node, w)?;
        }
        w.u32(u32::try_from(self.retained_call_cost(callee)).ok()?);
        Some(())
    }

    /// What a call does by its callee's body and all it calls: the resolved
    /// effects, a function of the program (#3037).
    fn effect_facts(&self, callee: &Callee, w: &mut Message<'_>) {
        w.u8(u8::from(self.call_may_write(callee)));
        if let Some(reads) = opt(ProgramEnv::call_reads(self, callee), w) {
            w.u64(reads);
        }
        let closed =
            |args: TyList| (self.run.pool.list_items(args).iter()).all(|&t| !self.is_open(t));
        let (lends, quiet) = match *callee {
            Callee::Item { def, targs } if closed(targs) => (
                self.declared_lends((def, targs)),
                self.quiet_item(def, targs),
            ),
            _ => (0, false),
        };
        w.u64(lends);
        w.u8(u8::from(quiet));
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
            "inert_handle" => {
                let def = t.def(r.u32())?;
                let args = t.list(r.u32())?;
                if let Some((inert, hash)) = opt(self.inert_handle(def, args), w) {
                    note_reads(&[def]);
                    w.u8(u8::from(inert));
                    w.hash(hash);
                }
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
