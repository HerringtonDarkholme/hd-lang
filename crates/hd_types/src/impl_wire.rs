//! The wire form of implementations: the rows of an [`ImplTable`] and the
//! member steps of a tuple template, for the solver of a stage in hd
//! (`selfhost/src/types/impl_rows.hd` reads them). An id is a row of the
//! message's tables.

use hd_base::DefId;
use hd_base::wire::Writer;

use crate::solver::{ImplOrigin, ImplTable, MemberOn, MemberStep, PlanStep};
use crate::wire::TableWriter;
use crate::{Ty, TyList};

/// One row of a table, without its rank: a reader has the rows in their
/// order.
#[derive(Clone, Debug)]
pub struct ImplRow {
    pub trait_: DefId,
    pub def: DefId,
    n_params: u8,
    head_self: Ty,
    head_args: TyList,
    head_outlives: bool,
    self_head_params: bool,
    plan: Vec<PlanStep>,
    assoc: Vec<(DefId, Ty)>,
    origin: ImplOrigin,
}

impl ImplRow {
    /// Row `i` of `t`.
    #[must_use]
    pub fn of(t: &ImplTable, i: usize) -> Self {
        Self {
            trait_: t.trait_[i],
            def: t.def[i],
            n_params: t.n_params[i],
            head_self: t.head_self[i],
            head_args: t.head_args[i],
            head_outlives: t.head_outlives.get(i).copied().unwrap_or(false),
            self_head_params: t.self_head_params.get(i).copied().unwrap_or(false),
            plan: t.plan[i].clone(),
            assoc: t.assoc[i].clone(),
            origin: t.origin[i],
        }
    }

    /// Writes it; `None` when a type of it has no wire form.
    pub fn write(&self, tables: &mut TableWriter<'_>, w: &mut Writer) -> Option<()> {
        w.u32(tables.def(self.trait_));
        w.u32(tables.def(self.def));
        w.u8(self.n_params);
        w.u32(tables.ty(self.head_self).ok()?);
        w.u32(tables.list(self.head_args).ok()?);
        w.u8(u8::from(self.head_outlives));
        w.u8(u8::from(self.self_head_params));
        w.len_of(&self.plan);
        for step in &self.plan {
            write_step(step, tables, w)?;
        }
        w.len_of(&self.assoc);
        for &(assoc, ty) in &self.assoc {
            w.u32(tables.def(assoc));
            w.u32(tables.ty(ty).ok()?);
        }
        write_origin(self.origin, tables, w);
        Some(())
    }
}

/// Writes where a row comes from.
pub fn write_origin(origin: ImplOrigin, tables: &mut TableWriter<'_>, w: &mut Writer) {
    match origin {
        ImplOrigin::Written => w.u8(0),
        ImplOrigin::Derived { template } => {
            w.u8(1);
            w.u32(tables.def(template));
        }
        ImplOrigin::Delegated { field } => {
            w.u8(2);
            w.u32(u32::from(field));
        }
        ImplOrigin::Error => w.u8(3),
        ImplOrigin::NumericFamily => w.u8(4),
        ImplOrigin::TupleTemplate => w.u8(5),
        ImplOrigin::UnionTemplate => w.u8(6),
    }
}

fn write_step(step: &PlanStep, tables: &mut TableWriter<'_>, w: &mut Writer) -> Option<()> {
    let (tag, param, def, args) = match *step {
        PlanStep::Bound {
            param,
            trait_,
            args,
        } => (0, param, trait_, args),
        PlanStep::Bind {
            param,
            trait_,
            args,
            ..
        } => (1, param, trait_, args),
        PlanStep::Call {
            param,
            args,
            suspend,
        } => (2, param, suspend, args),
    };
    w.u8(tag);
    w.u8(param);
    w.u32(tables.def(def));
    w.u32(tables.list(args).ok()?);
    if let PlanStep::Bind { assoc, target, .. } = *step {
        w.u32(tables.def(assoc));
        w.u8(target);
    }
    Some(())
}

/// Writes the member steps of a tuple template, or that it has no plan.
pub fn write_plan(
    steps: Option<&[MemberStep]>,
    tables: &mut TableWriter<'_>,
    w: &mut Writer,
) -> Option<()> {
    w.u8(u8::from(steps.is_some()));
    let steps = steps.unwrap_or(&[]);
    w.len_of(steps);
    for step in steps {
        w.u8(match step.on {
            MemberOn::Elements => 0,
            MemberOn::RestItem => 1,
            MemberOn::RestList => 2,
        });
        w.u32(tables.def(step.trait_));
        w.u32(tables.list(step.args).ok()?);
    }
    Some(())
}
