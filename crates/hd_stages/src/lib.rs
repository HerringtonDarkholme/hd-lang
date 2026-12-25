#![forbid(unsafe_code)]
//! The compiler's stages written in hd (`selfhost/`), as portable Wasm
//! modules that the last release built (`scripts/build-stages.sh`). They are
//! bytes of the program that runs them, as the Node host is, so `cargo
//! install`, a test binary and a shipped `hd` find them alike.
//!
//! Prior art: rustc and Go build themselves with an earlier release of
//! themselves; hd does so for the stages only, since Rust builds the rest.

/// A stage's module, or how to get it when this build has none.
pub type Stage = Result<&'static [u8], &'static str>;

include!(concat!(env!("OUT_DIR"), "/stages.rs"));

#[cfg(test)]
mod tests {
    /// CI builds every stage; elsewhere a build may have none yet.
    #[test]
    fn a_stage_is_a_module_or_says_how_to_get_one() {
        for (name, stage) in super::ALL {
            match stage {
                Ok(module) => assert!(module.starts_with(b"\0asm"), "{name}"),
                Err(why) => assert!(why.contains("scripts/build-stages.sh"), "{name}: {why}"),
            }
        }
    }
}
