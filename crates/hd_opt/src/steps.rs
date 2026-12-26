//! The build inputs that the driver and the link gate a step of the body
//! pipeline by. The pipeline itself, with every step's gate and reads, is
//! hd (`selfhost/src/opt/steps.hd`); this holds the inputs, by which a
//! cached body is keyed ([`Gates::key`]), and the steps that Rust asks of.
//!
//! rustc's query system and Zig's cache key a result by the inputs it
//! reads; here the key holds every input rather than only those of the
//! steps that ran. The steps' own code is in the store's toolchain key.

use hd_base::{BuildProfile, Hash128, StableHasher};

use crate::passes::{Knobs, Pipeline, flags};

/// A build input a step's gate or its output reads, besides its body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// A pipeline flag ([`flags`]).
    Flag(u32),
    /// The release build profile: overflow wraps.
    Release,
}

/// A step that Rust asks the gates of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// What the body's code says of its parameters.
    Summarize,
    /// Bounds checks proved in range.
    Prove,
    /// The owned verifier on the elaborated form.
    VerifyElaborated,
    /// Fact lookups proved and folded.
    FactProofs,
    /// Small read-only reference arguments passed by value.
    ArgPromote,
    /// Emission and the link's optimizer.
    Emit,
}

/// Every gate input of a build: the only way a step reads one.
#[derive(Clone, Copy, Debug)]
pub struct Gates {
    flags: u32,
    knobs: Knobs,
    profile: BuildProfile,
    checked: bool,
    verify: bool,
    /// [`Gates::key`], made once.
    key: Hash128,
}

impl Gates {
    #[must_use]
    pub fn new(pipeline: &Pipeline, profile: BuildProfile, checked: bool, verify: bool) -> Self {
        Self {
            flags: pipeline.flags,
            knobs: pipeline.knobs,
            profile,
            checked,
            verify,
            key: Hash128::default(),
        }
        .keyed()
    }

    fn keyed(mut self) -> Self {
        self.key = self.compute_key();
        self
    }

    /// Whether the build is checked: an input to emission, read outside
    /// the body steps too.
    #[must_use]
    pub fn checked(&self) -> bool {
        self.checked
    }

    /// Whether the owned verifier runs: the gate of the verifier steps,
    /// and of the cache-hit audit.
    #[must_use]
    pub fn verifies(&self) -> bool {
        self.verify
    }

    /// Whether `step` runs in this build.
    #[must_use]
    pub fn runs(&self, step: Step) -> bool {
        let flag = match step {
            Step::Prove | Step::Emit => return true,
            Step::VerifyElaborated => return self.verify,
            Step::Summarize => flags::SUMMARIES,
            Step::FactProofs => flags::FACT_PROOFS,
            Step::ArgPromote => flags::ARG_PROMOTE,
        };
        self.flags & flag != 0
    }

    /// Input `i`, which `_step`'s output depends on.
    #[must_use]
    pub fn reads(&self, _step: Step, i: Input) -> bool {
        match i {
            Input::Flag(f) => self.flags & f != 0,
            Input::Release => self.profile == BuildProfile::Release,
        }
    }

    /// The key of every output a step makes: each gate input.
    #[must_use]
    pub fn key(&self) -> Hash128 {
        self.key
    }

    fn compute_key(&self) -> Hash128 {
        let mut h = StableHasher::new("body-steps");
        let Self {
            flags,
            knobs:
                Knobs {
                    max_insts,
                    max_depth,
                    cold_spill,
                },
            profile,
            checked,
            verify,
            key: _,
        } = *self;
        for word in [flags, max_insts, max_depth, cold_spill as u32] {
            h.u32(word);
        }
        h.u8(profile as u8);
        h.u8(u8::from(checked));
        h.u8(u8::from(verify));
        h.finish()
    }
}

impl Default for Gates {
    /// The dev pipeline's gates, in a checked profile that is no checked
    /// build and does not verify.
    fn default() -> Self {
        Self::new(&crate::passes::DEV, BuildProfile::Checked, false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passes::{DEV, OPTIMIZED_WASMTIME};

    /// Every flag a pipeline may set, each gate input, and each knob
    /// changes the key: no input reaches a step without it.
    #[test]
    fn each_gate_input_changes_the_key() {
        let base = Gates::new(&DEV, BuildProfile::Checked, false, false);
        let mut seen = vec![base.key()];
        let mut flips: Vec<Gates> = Vec::new();
        for bit in 0..32 {
            if OPTIMIZED_WASMTIME.flags & (1 << bit) != 0 {
                flips.push(Gates {
                    flags: 1 << bit,
                    ..base
                });
            }
        }
        flips.push(Gates {
            profile: BuildProfile::Release,
            ..base
        });
        flips.push(Gates {
            checked: true,
            ..base
        });
        flips.push(Gates {
            verify: true,
            ..base
        });
        flips.push(Gates {
            knobs: OPTIMIZED_WASMTIME.knobs,
            ..base
        });
        for g in flips {
            let k = g.keyed().key();
            assert!(!seen.contains(&k), "{g:?} shares a key");
            seen.push(k);
        }
    }
}
