//! The whole-program ownership pass: one run after collection, over every
//! instance's TIR, for the decisions that need a fact of every body, which
//! the per-body passes cannot see. Today: what each instance receives lent
//! ([`Env::program_lent`]), which collection then puts on
//! each call once (`hd_mono::Collected::decide_lending`). It writes a table
//! of its own: the summaries stay as each component left them, which is
//! all the passes and the inliner read.

use hd_base::StageResult;
use hd_mono::ProgramEnv as _;
use hd_tir::BodyKind;

use super::super::Env;

impl Env<'_> {
    /// Release: what each instance its summary lends receives lent
    /// (`lends` of `pkg.program.build` for the others). A derive's generated body serves every
    /// instance of a trait method's own parameters, so its passes cannot
    /// name the instance it calls: no instance of a method lends a
    /// parameter such a call passes with a count, and a caller that read it
    /// as lent gives it a count of its own.
    ///
    /// # Errors
    /// The stage failed on those calls.
    pub(crate) fn own_program<'b>(
        &self,
        bodies: impl Iterator<Item = &'b hd_tir::Body>,
    ) -> StageResult<()> {
        let Some(all) = &self.run.summaries else {
            return Ok(());
        };
        let derived: Vec<_> = (bodies.filter(|b| b.kind == BodyKind::DeriveInstance)).collect();
        let unnamed = self.open_owned(&derived)?;
        all.recorded.lent_after_collection(|&(item, _), lent| {
            let owner = hd_base::DefId::from_raw(
                (self.run.names().paths)
                    .parent(hd_base::PathId::from_raw(item.raw()))
                    .raw(),
            );
            for &(m, k) in &unnamed {
                if m == item || self.impl_method(owner, m) == Some(item) {
                    *lent &= !(1 << k);
                }
            }
        });
        Ok(())
    }
}
