//! What the solver of a stage in hd asks of the driver beside the
//! declarations (`docs/compiler/type-checking.md` (trait solver) §3.2): which
//! unit declares a name, and the member steps of a tuple template.

use crate::intern::{PathKind, PathTable};
use hd_base::{DefId, HashMap, PathId, UnitId};

use crate::pool::TyList;

/// Which members of a tuple a member step asks about
/// (`annot.walker.obligation`, `annot.walker.obligation.rest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberOn {
    /// Every element before a rest element.
    Elements,
    /// A rest element `List[I]...`, through its item type `I`: the walker
    /// implements `rest`, and the bound is `rest`'s.
    RestItem,
    /// A rest element `List[I]...`, as its `List[I]` member: the walker,
    /// describer or source does not implement `rest`, and the bound is
    /// `member`'s.
    RestList,
}

/// One member step of a tuple template's bound plan (§3.9): the
/// strengthened bound of the walker, describer or source the template
/// passes, over the template's `T` and [`MEMBER_PARAM`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MemberStep {
    pub on: MemberOn,
    pub trait_: DefId,
    pub args: TyList,
}

/// Which unit declares what: module path node to unit, built once per
/// run from the module table.
#[derive(Debug, Default)]
pub struct OwnerMap {
    by_module: HashMap<PathId, UnitId>,
}

impl OwnerMap {
    pub fn insert(&mut self, module: PathId, unit: UnitId) {
        self.by_module.insert(module, unit);
    }

    /// The unit of the module that declares `d`.
    #[must_use]
    pub fn owner(&self, paths: &PathTable, d: DefId) -> Option<UnitId> {
        let mut p = PathId::from_raw(d.raw());
        while p.get().is_some() && !matches!(paths.kind(p), PathKind::Module | PathKind::Package) {
            p = paths.parent(p);
        }
        self.by_module.get(&p).copied()
    }
}
