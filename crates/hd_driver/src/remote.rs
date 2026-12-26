//! What the generated parts of remote traits read of the program
//! (`pkg.mono.remote`, `module.remote.*`): the build ID, and whether std's
//! `Stub` answers a trait.

use hd_base::{DefId, HashSet, SliceSort as _};
use hd_types::sealed::Declarations;
use hd_types::{Ty, TyData};

use super::Env;

impl Env<'_> {
    /// Whether `trait_` extends `Remote`, directly or through another
    /// trait (`module.remote.trait`). Cost: its supertraits once.
    pub(super) fn is_remote_trait(&self, trait_: DefId) -> bool {
        let remote = self.sealed.remote;
        let mut seen = HashSet::default();
        let mut stack = vec![trait_];
        while let Some(t) = stack.pop() {
            if t == remote || !seen.insert(t) {
                continue;
            }
            for &s in Declarations::supertraits(self, t) {
                if let TyData::TraitValue { def, .. } = self.run.pool.get(s) {
                    if def == remote {
                        return true;
                    }
                    stack.push(def);
                }
            }
        }
        false
    }

    /// Whether `self_ty` is std's `Stub` and `trait_` a remote trait: the
    /// stub answers every remote trait, each method generated
    /// (`module.remote.stub`).
    pub(super) fn stub_answers(&self, trait_: DefId, self_ty: Ty) -> bool {
        matches!(self.run.pool.get(self_ty), TyData::Adt(hd_types::AdtId::Declared(def), _) if def == self.run.known.stub)
            && self.is_remote_trait(trait_)
    }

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

    /// Parameter `k` of `sig`, of type `ty`, as its body holds it: a `Wire`
    /// crossing parameter is its literal's code (`fn.crossing.lift`).
    pub(super) fn crossing_param(&self, sig: &hd_iface::FnSig, k: usize, ty: Ty) -> Ty {
        let wire = self.run.known.wire;
        if !(sig.crossing.iter()).any(|c| usize::from(c.param) == k && c.marker == wire) {
            return ty;
        }
        self.run.known.crossing_code(self.run.pool.types(), ty)
    }
}

/// The low 64 bits of a digest, a wire number's width.
fn low_bits(h: hd_base::Hash128) -> u64 {
    u64::try_from(h.0 & u128::from(u64::MAX)).unwrap_or(0)
}
