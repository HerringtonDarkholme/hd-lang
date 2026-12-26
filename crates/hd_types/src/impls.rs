//! The implementations a program declares, as the solver of a stage in hd
//! reads them (`selfhost/src/types/impl_rows.hd`, `docs/compiler/type-checking.md`
//! (trait solver) §3.2, §3.3): a unit's rows, and how a goal's owner lookup
//! reaches each of them.

use hd_base::{DefId, HashMap, PathId, UnitId};
use hd_intern::{PathKind, PathTable};

use crate::AdtId;
use crate::pool::{Ty, TyData, TyList, Types};

/// The table id of the asking module's own impls. Its rows sit in its
/// unit's table too; this table is read first, as before owner lookup.
pub const OWN_TABLE: u32 = u32::MAX - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImplOrigin {
    Written,
    Derived { template: DefId },
    Delegated { field: u16 },
    Error,
    NumericFamily,
    TupleTemplate,
    UnionTemplate,
}

/// One step of an impl's bound plan (§3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanStep {
    Bound {
        param: u8,
        trait_: DefId,
        args: TyList,
    },
    /// `P < Tr[A, Name = Q]` with `Q` a bare impl parameter: `Q` is the
    /// normal form of `<P as Tr[A]>::Name` (`trait.overlap.constrained-binding`).
    Bind {
        param: u8,
        trait_: DefId,
        args: TyList,
        assoc: DefId,
        target: u8,
    },
    /// `P < Fn[I, O, $R]` or `FnMut`: a concrete `P`'s one callable
    /// instantiation fixes the impl parameters `I`, `O` and `R` name
    /// (`trait.overlap.constrained-binding`). `suspend` is `Suspend`, a
    /// suspending callable's constructor output.
    Call {
        param: u8,
        args: TyList,
        suspend: DefId,
    },
}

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

/// A module's or unit's impls (§3.3): rows in stable path order, by trait and
/// then by impl.
#[derive(Clone, Debug, Default)]
pub struct ImplTable {
    pub trait_: Vec<DefId>,
    pub def: Vec<DefId>,
    pub n_params: Vec<u8>,
    pub head_self: Vec<Ty>,
    pub head_args: Vec<TyList>,
    /// Written head slots require positional outlives checking.
    pub head_outlives: Vec<bool>,
    /// Validated declaration fact: all parameters occur in the self head.
    pub self_head_params: Vec<bool>,
    pub plan: Vec<Vec<PlanStep>>,
    pub assoc: Vec<Vec<(DefId, Ty)>>,
    pub origin: Vec<ImplOrigin>,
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

    /// The unit that owns a type's outer constructor: a declared type or
    /// a trait value's trait. Built-in heads, parameters and variables own
    /// nothing.
    #[must_use]
    pub(crate) fn owner_of_ty(&self, paths: &PathTable, pool: Types<'_>, t: Ty) -> Option<UnitId> {
        match pool.get(t) {
            TyData::Adt(AdtId::Declared(def), _) | TyData::TraitValue { def, .. } => {
                self.owner(paths, def)
            }
            _ => None,
        }
    }
}

/// One unit's impls, built once per run from its interface (§3.2).
#[derive(Debug, Default)]
pub struct UnitImpls {
    pub table: ImplTable,
    /// The `arg_impls` section: rows the unit owns only through a trait
    /// argument, in row order (trait, then impl, by content rank).
    pub arg_impls: Vec<u32>,
    /// Rows no owner unit holds: std's impls for built-in targets kept
    /// in another std unit, and impls the ownership check rejected
    /// (`nonlocal-impl`, `orphan-impl`), which stay visible so their uses
    /// add no second error.
    pub unowned: Vec<u32>,
}

impl UnitImpls {
    /// Sorts a unit's rows by how owner lookup reaches them.
    #[must_use]
    pub fn new(
        unit: UnitId,
        table: ImplTable,
        pool: Types<'_>,
        paths: &PathTable,
        owners: &OwnerMap,
    ) -> Self {
        let mine = |o: Option<UnitId>| o == Some(unit);
        let mut arg_impls = Vec::new();
        let mut unowned = Vec::new();
        for r in 0..table.def.len() {
            if mine(owners.owner(paths, table.trait_[r]))
                || mine(owners.owner_of_ty(paths, pool, table.head_self[r]))
            {
                continue;
            }
            let row = crate::word(r);
            if pool
                .list_items(table.head_args[r])
                .iter()
                .any(|a| mine(owners.owner_of_ty(paths, pool, *a)))
            {
                arg_impls.push(row);
            } else {
                unowned.push(row);
            }
        }
        UnitImpls {
            table,
            arg_impls,
            unowned,
        }
    }

    /// Whether the unit joins the impl universe of a closure holding it.
    #[must_use]
    pub fn in_universe(&self) -> bool {
        !self.arg_impls.is_empty() || !self.unowned.is_empty()
    }
}
