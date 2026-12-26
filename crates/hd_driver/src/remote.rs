//! What the generated parts of remote traits read of the program and the
//! stage does not have (`pkg.mono.remote`, `module.remote.*`): the build ID.

use hd_base::SliceSort as _;

use super::Env;

impl Env<'_> {
    /// The build ID every frame carries (`module.remote.handle-call.build`):
    /// the toolchain key and the path and source hash of each library and
    /// executable module, which every executable of a build holds alike.
    /// Cost: one pass over the program's modules, once per build.
    pub(super) fn build_id(&self) -> u64 {
        *self.p.build_id.get_or_init(|| {
            let run = self.run;
            let mut modules: Vec<_> = (0..run.table.modules.len())
                .filter(|&m| {
                    matches!(
                        run.table.modules[m].role,
                        hd_project::Role::Lib | hd_project::Role::Exe
                    )
                })
                .map(|m| (&run.table.modules[m].path, run.skim_of(m).file.source_hash))
                .collect();
            modules.sort_stable_by(|a, b| a.0.cmp(b.0));
            let mut h = hd_base::StableHasher::new("remote-build-id");
            h.hash(run.toolchain);
            for (path, source) in modules {
                h.bytes(path.as_bytes());
                h.hash(source);
            }
            low_bits(h.finish())
        })
    }
}

/// The low 64 bits of a digest, a wire number's width.
fn low_bits(h: hd_base::Hash128) -> u64 {
    u64::try_from(h.0 & u128::from(u64::MAX)).unwrap_or(0)
}
