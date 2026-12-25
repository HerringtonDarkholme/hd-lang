//! The declarations a proof of annotation facts reads.

use hd_base::DefId;
use hd_mono::ProgramEnv as _;
use hd_tir::ir::{Body, Callee, NONE, Ref, Tag};
use hd_types::{AdtId, Ty, TyData, TyList};

use super::Env;

/// What a proof of annotation facts reads of the program
/// (`selfhost/src/mono/origins.hd`).
impl Env<'_> {
    pub(crate) fn fact_handle_type(&self, ty: Ty) -> bool {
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
    /// The fact list type: the list `Facts.items` shares.
    pub(crate) fn fact_items_type(&self) -> Option<Ty> {
        let shared = self.data_fields(self.run.known.facts)?.first().copied()?;
        Some(match self.run.pool.get(shared) {
            TyData::Ref { inner, .. } => inner,
            _ => shared,
        })
    }
    pub(crate) fn fact_value_type(&self) -> Ty {
        let facts = AdtId::Declared(self.run.known.facts);
        self.run.pool.intern_ty(&TyData::Adt(facts, TyList::EMPTY))
    }
    /// The list protocol a fact list is built by
    /// (`std-iter.literal.traits`): what starts a list, and what adds one
    /// item to it.
    pub(crate) fn fact_builder(&self) -> (DefId, DefId) {
        let b = &self.run.known.boundary;
        (b.list_with_capacity, b.push)
    }
    /// The start's instance at the fact list type, then each call it
    /// forwards to ([`forwarded_call`]), once per run:
    /// read from the checked bodies, as the inliner may copy a callee at
    /// any step of that chain. Cost: one instantiated body per step; a
    /// step that repeats a call ends the walk.
    pub(crate) fn fact_start_forwards(&self) -> std::sync::Arc<[(DefId, TyList)]> {
        self.run
            .fact_forwards
            .get_or_init(|| {
                let mut out = Vec::new();
                let Some(items) = self.fact_items_type() else {
                    return out.into();
                };
                let pool = &self.run.pool;
                let TyData::Adt(_, elems) = pool.get(items) else {
                    return out.into();
                };
                let from_list = self.run.known.boundary.from_list;
                let Some(chosen) = Env::select_choice(self, from_list, items, elems) else {
                    return out.into();
                };
                let start = Callee::TraitMethod {
                    trait_: from_list,
                    method: self.fact_builder().0,
                    self_ty: items,
                    targs: elems,
                    choice: chosen.choice(),
                };
                let mut node = Env::impl_target(self, &start);
                out.extend(node);
                while let Some(at) = node
                    && let Some(body) = self.checked_instance(at)
                    && let Some(next) = forwarded_call(&body)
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
}

/// The call `body` gives its result by: its root's value, through blocks
/// and inlined calls' copies, when that is a call of an item whose one
/// argument is the body's first parameter as it came. `None` for any
/// other body.
fn forwarded_call(body: &Body) -> Option<(DefId, TyList)> {
    let param = *hd_tir::own::params(body).first()?;
    let mut v = *body.sub_root.first()?;
    loop {
        let i = v as usize;
        v = match body.tags.get(i)? {
            Tag::Block if body.data[i][1] != NONE => body.data[i][1],
            Tag::Scope => body.wrapper_value(i)?,
            Tag::Call => break,
            _ => return None,
        };
        Ref(v).as_inst()?;
    }
    let i = v as usize;
    let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(body, i) else {
        return None;
    };
    let &[arg] = body.call_args(i) else {
        return None;
    };
    let a = Ref(arg).as_inst()?.0 as usize;
    (body.tags[a] == Tag::Read
        && body
            .local_read(a)
            .is_some_and(|l| l.idx() == param as usize)
        && (0..body.len()).all(|k| {
            body.stored_local(k)
                .is_none_or(|(l, _)| l.idx() != param as usize)
        }))
    .then_some((def, targs))
}
