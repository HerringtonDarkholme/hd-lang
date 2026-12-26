//! A program's instances (`docs/compiler/data-structures.md` §3.22).

use hd_base::HashMap;
use hd_base::SliceSort as _;
use hd_base::{DefId, Hash128, InstId};

use hd_types::TyList;

/// Which code of its item an instance is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sub {
    /// A body of the item's TIR: 0 for the item's own, `k` for its
    /// closure body `k`.
    Body(u16),
    /// A function reference's adapter, which has no TIR (`crates/hd_mono/DESIGN.md`
    /// §13.11): its code forwards to one call that collection records as
    /// instruction 0.
    Adapter,
}

/// The per-program instance table (`docs/compiler/data-structures.md` §3.22),
/// in the collector's order (`selfhost/src/mono/instances.hd`).
#[derive(Default, Debug)]
pub struct InstanceTable {
    pub item: Vec<DefId>,
    pub sub: Vec<Sub>,
    pub args: Vec<TyList>,
    /// The first requesting user instruction on the instantiation path.
    /// Std and generated edges inherit it. A declaration is the fallback
    /// for a root without an instruction; never part of an instance key.
    pub origin: Vec<hd_tir::SourceAt>,
    pub key: Vec<Hash128>,
    /// Per instance, bit k: it receives its value parameter k lent, decided
    /// once after the whole-program pass (`Collected.decide_lending` of `pkg.mono.program`);
    /// empty until then.
    pub lent: Vec<u64>,
    /// The instances with no known closure and no default, by what they are.
    pub(crate) plain: HashMap<(DefId, Sub, TyList), InstId>,
}

// Provenance is one 12-byte value per instance, not part of its key.
const _: () = assert!(core::mem::size_of::<hd_tir::SourceAt>() == 12);

/// How far an instance's type arguments may grow along its chain (§13.4).
pub const MAX_DEPTH: u8 = 32;

impl InstanceTable {
    /// What instance `id` receives lent ([`InstanceTable::lent`]); none
    /// before lending is decided.
    #[must_use]
    pub fn lent(&self, id: InstId) -> u64 {
        self.lent.get(id.idx()).copied().unwrap_or(0)
    }

    /// The plain instance of `item`'s code `sub` at `args`, if collected.
    #[must_use]
    pub fn get(&self, item: DefId, sub: Sub, args: TyList) -> Option<InstId> {
        self.plain.get(&(item, sub, args)).copied()
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.item.len()
    }
    /// Content order: by instance key (§6.5), never by id.
    #[must_use]
    pub fn content_order(&self) -> Vec<InstId> {
        // cost: the same table-length scan, retaining its u32 instance ids.
        let mut ids: Vec<InstId> = (0u32..).take(self.len()).map(InstId::from_raw).collect();
        ids.sort_stable_by_key(|i| self.key[i.idx()]);
        ids
    }
}
