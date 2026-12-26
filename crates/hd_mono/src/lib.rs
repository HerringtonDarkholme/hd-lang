#![forbid(unsafe_code)]
//! `hd_mono`: what a collected program is (`Collected`: the
//! `InstanceTable`, each call's target, the vtables), read from the
//! optimizer's stage (`told`), which collects it
//! (`selfhost/src/mono/collect.hd`, `crates/hd_mono/DESIGN.md` §13.1 to
//! §13.3); instance keys and A1 classes from `layout`; and trait selection
//! through the solver's `select` plus a head match. Reads TIR and
//! interfaces only, never syntax.

pub mod layout;
pub mod told;

use hd_base::HashMap;
use std::sync::Arc;

use hd_base::{DefId, Hash128, InstId};
use hd_tir::Body;
use hd_types::{InternPool, Ty, TyList};

mod type_depth;

pub use type_depth::type_argument_depth;

pub use crate::layout::Sub;

/// Where calls go: the callee's instance, its item, arguments and result type
/// under its own arguments (an erased result is cast back at the caller).
/// Each distinct target is one row.
#[derive(Clone, Debug)]
pub struct CallTarget {
    pub item: DefId,
    pub args: TyList,
    pub ret: Ty,
    /// The receiver's type of a built-in family's method.
    pub self_ty: Option<Ty>,
}

/// What an instance's unit key reads of what collection recorded for its code (`selfhost/src/mono/unit_facts.hd`).
#[derive(Debug, Default)]
pub struct Unit {
    /// Its key, where each of its instructions goes, the closures its types
    /// reach, its slot facts, its loans, what it receives lent, and whether
    /// only the host calls it, by content.
    pub digest: Hash128,
    /// The distinct call targets that its code names, as rows of
    /// [`Collected::targets`] in the order of its instructions.
    pub targets: Vec<u32>,
    /// Each instruction that makes a trait value, in order, with its table.
    pub vtables: Vec<(u32, u32)>,
    /// The types whose objects a loan may hold that its accesses reach.
    pub reached: Vec<Ty>,
}

/// The output of `Collect` (`crates/hd_mono/DESIGN.md` §11.3), as the driver
/// reads it.
#[derive(Debug, Default)]
pub struct Collected {
    pub table: InstanceTable,
    pub targets: Vec<CallTarget>,
    /// Per instance.
    pub units: Vec<Unit>,
    /// The init bodies' instances, in initialization order.
    pub inits: Vec<Hash128>,
    /// The traits of the values that the host gives the functions it runs.
    pub traits: Vec<DefId>,
    /// The bodies the compiler writes for an intrinsic at one type that the
    /// program reaches, by `(intrinsic, type)`.
    pub supplied: HashMap<(DefId, Ty), Arc<Body>>,
    /// Bodies whose constant defaults were folded before collection.
    pub instance_bodies: HashMap<InstId, Arc<Body>>,
    /// Whether every method with a slot keeps it (`Collected.keeps` of
    /// `selfhost/src/mono/program.hd`): a REPL session's, whose later inputs
    /// call the tables built earlier.
    pub all_slots: bool,
    /// A program that starts threads (`thread_spawn`): its heap is shared
    /// (`module.rt.thread.heap`).
    pub threads: bool,
    /// The program as the stages read it (`pkg.mono.file`).
    pub file: Vec<u8>,
    /// What every unit's emission reads of the whole program
    /// (`selfhost/src/mono/whole.hd`, `selfhost/src/mono/loans.hd`,
    /// `selfhost/src/mono/bindings.hd`), by content.
    pub link: Hash128,
    /// For a test program that may be split, the first case of each chunk
    /// after the first (`selfhost/src/mono/chunks.hd`).
    pub cuts: Vec<u32>,
}

impl Collected {
    /// The TIR of an instance whose item is an intrinsic that the compiler
    /// writes a body for, at the instance's type. `build_id`'s, which has no
    /// type argument, is keyed at `void`.
    #[must_use]
    pub fn supplied_body(&self, pool: &InternPool, item: DefId, args: TyList) -> Option<&Body> {
        let self_ty = (pool.list_items(args).first().copied())
            .or_else(|| (args == TyList::EMPTY).then_some(Ty::VOID))?;
        self.supplied.get(&(item, self_ty)).map(AsRef::as_ref)
    }
}

pub use layout::InstanceTable;
