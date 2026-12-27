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

pub use crate::layout::Sub;

/// What provides the packages' host traits that a program's entry needs, by
/// which its engine is chosen (`selfhost/src/mono/starts.hd`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Providers {
    /// It needs none.
    #[default]
    None,
    /// A C library does, each.
    Libraries,
    /// Another does, one at least.
    Other,
}

/// The output of `Collect` (`crates/hd_mono/DESIGN.md` §11.3), as the driver
/// reads it.
#[derive(Debug, Default)]
pub struct Collected {
    pub table: InstanceTable,
    /// The init bodies' instances, in initialization order.
    pub inits: Vec<Hash128>,
    /// What provides the packages' traits among the values that the host gives
    /// the functions it runs.
    pub providers: Providers,
    /// The bodies the compiler writes for an intrinsic at one type that the
    /// program reaches, by `(intrinsic, type)`.
    pub supplied: HashMap<(DefId, Ty), Arc<Body>>,
    /// Bodies whose constant defaults were folded before collection.
    pub instance_bodies: HashMap<InstId, Arc<Body>>,
    /// The program as the stages read it (`pkg.mono.file`).
    pub file: Vec<u8>,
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
