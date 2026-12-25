//! The declarations a proof of annotation facts reads.

use hd_base::DefId;
use hd_mono::ProgramEnv as _;
use hd_types::{AdtId, Ty, TyData, TyList};

use super::Env;

/// What a proof of annotation facts reads of the program
/// (`selfhost/src/mono/origins.hd`).
impl Env<'_> {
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
}
