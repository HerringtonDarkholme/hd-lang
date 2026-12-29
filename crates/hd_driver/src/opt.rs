//! What a build's settings say of its bodies: the inputs that the steps of the
//! body pipeline are gated by. Which steps run for them is hd's
//! (`selfhost/src/opt/pipeline.hd`, `selfhost/src/opt/steps.hd`).
//!
//! rustc's query system and Zig's cache key a result by the inputs it reads;
//! here the key holds every input rather than those of the steps that ran.
//! The steps and the pipelines are in the store's toolchain key.

use hd_base::{BuildProfile, EngineTarget, Hash128, OptLevel, StableHasher};

/// Every such input of a build.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gates {
    /// Whether the build is for `native`: V8 and browsers have the same steps.
    pub(crate) native: bool,
    pub(crate) optimized: bool,
    /// Whether overflow wraps.
    pub(crate) release: bool,
    /// Whether counts are audited.
    pub(crate) checked: bool,
    /// Whether the owned verifier runs.
    pub(crate) verify: bool,
    /// Whether the steps before the link are `native`'s own. Those of a dev
    /// build are the same for each engine (`selfhost/src/opt/pipeline.hd`).
    pub(crate) native_steps: bool,
    /// The key of every output of the steps before the link. So what a dev
    /// build for one engine makes serves one for another.
    pub(crate) steps: Hash128,
    /// The key of what a build links.
    pub(crate) key: Hash128,
}

impl Gates {
    pub(crate) fn new(
        (target, level): (EngineTarget, OptLevel),
        profile: BuildProfile,
        checked: bool,
        verify: bool,
    ) -> Self {
        let native = target == EngineTarget::Native;
        let optimized = level == OptLevel::Optimized;
        let release = profile == BuildProfile::Release;
        let native_steps = native && optimized;
        let keyed = |engine| {
            let mut h = StableHasher::new("body-steps");
            for on in [engine, optimized, release, checked, verify] {
                h.u8(u8::from(on));
            }
            h.finish()
        };
        Self {
            native,
            native_steps,
            optimized,
            release,
            checked,
            verify,
            steps: keyed(native_steps),
            key: keyed(native),
        }
    }
}
