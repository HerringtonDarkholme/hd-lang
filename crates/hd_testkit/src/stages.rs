//! Plain hd stage cases under `tests/cases/<topic>/`, with separate
//! generated outputs under `tests/baselines/<topic>/` (#675).
//! The runner is hd (`selfhost/src/cases`): it reads a case's header, makes
//! every build and view, and compares, shows and blesses the baselines.
//! [`cases`] runs it, `drives` runs the driver for it, and [`node_host`] its
//! programs.

mod cases;
mod drives;
pub mod node_host;
pub use cases::{
    Built, Did, Goal, Wanted, build, count_reasons, module, program_wasm, run_checks, run_dir, show,
};
pub use drives::{Ask, Drives, shared_store};

/// Runs a module made for hd's own engine, or its test cases, as
/// [`node_host::run`] and [`node_host::run_tests`] do others. The caller gives
/// it, so that the test kit does not hold an engine.
pub type Native = fn(&[u8], Option<&str>) -> Result<node_host::Ran, String>;

#[cfg(test)]
mod tests {
    use super::{program_wasm, show};

    /// A `std` build links the case as std's module, so a program only std
    /// may write builds (#2324); the ordinary build refuses it.
    #[test]
    fn a_std_build_links_the_case_in_the_std_package() {
        const TEXT: &str = include_str!("stages/programs/std_only_use.hd");
        let refused = program_wasm(TEXT, "dev").expect_err("only std may use it");
        assert!(refused.contains("std-only-use"), "{refused}");
        program_wasm(TEXT, "std").expect("the std build links");
        let functions = |build: &str| {
            let text = format!("# @dump: functions\n# @build: {build}\n{TEXT}");
            show(&text, "functions").expect("a view")
        };
        let linked = functions("std");
        assert!(linked.contains("rt_tests.stage_case"), "{linked}");
        assert!(!functions("dev").contains("rt_tests.stage_case"));
    }

    #[test]
    fn a_helper_selector_names_an_emitted_function_or_fails_its_case() {
        let failed = |text: &str| show(text, "wat").expect_err("an unknown selector fails");
        let misspelt = failed(include_str!("stages/programs/misspelt_helper.hd"));
        assert!(
            misspelt.contains("`@helper app/main/valeu` names no function")
                && misspelt.contains("near: app/main/value"),
            "{misspelt}"
        );
        // A release build asks its dev build before it fails.
        let unknown = failed(include_str!("stages/programs/unknown_helper.hd"));
        assert!(
            unknown.contains("`@helper no/such/helper` names no function this build or its dev build emits; no emitted function's name is near"),
            "{unknown}"
        );
    }
    #[test]
    fn virtual_modules_reach_every_compiler_view_without_leaking_their_spans() {
        let text = "# @dump: tir own wat counts layout\n# @file: main.hd\nuse pkg.other.answer\n\nfn result() -> i32: answer()\n\n# @file: other.hd\npub fn answer() -> i32: +42\n";
        for view in ["tir", "own", "wat", "counts", "layout"] {
            let out = show(text, view).unwrap();
            assert!(out.contains("fn result()"), "{view}: {out}");
            assert!(!out.contains("pub fn answer()"), "{view}: {out}");
        }
    }
}
