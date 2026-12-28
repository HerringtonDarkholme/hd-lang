//! Plain hd stage cases under `tests/cases/<topic>/`, with separate
//! generated outputs under `tests/baselines/<topic>/` (#675).
//! The runner is hd (`selfhost/src/cases`): it reads a case's header, makes
//! every view, and compares, shows and blesses the baselines. [`cases`] runs
//! it, [`builds`] makes the builds that its views need, [`answers`] gives it
//! what they are, and [`node_host`] runs their programs.

mod answers;
mod builds;
mod cases;
pub mod node_host;
pub mod spans;
pub use cases::{parse, run_dir, show};

use serde::{Deserialize, Deserializer, de::Error as _};

/// One plain source case, with header-selected views and builds
/// (`selfhost/src/cases/case.hd`, whose JSON this and its parts read).
#[derive(Clone, Debug, Deserialize)]
pub struct Case {
    pub program: Program,
    pub dumps: Vec<String>,
    /// The builds each view shows, as `@build` writes them, `|` between
    /// two (`# @build: dev | release checked`); one `dev` build by default.
    pub builds: Vec<(String, Build)>,
}

/// A case's main module and what its header adds (`Program` of
/// `selfhost/src/cases/case.hd`, which says what each is).
#[derive(Clone, Debug, Deserialize)]
pub struct Program {
    pub text: String,
    pub files: Vec<(String, String)>,
    pub profile: Option<Vec<String>>,
    host: Option<hd_project::HostDeclarations>,
    pub repl: Option<u32>,
    pub fuel: Option<u64>,
    pub main: String,
    pub entries: Vec<String>,
    pub filter: Option<String>,
    pub package: String,
    pub single_file: bool,
    #[serde(deserialize_with = "wasm_target")]
    pub wasm_target: hd_driver::WasmTarget,
    pub std_module: Option<String>,
    pub deps: Vec<CaseDependency>,
}

/// A dependency package of a case: the key the root requires it by and
/// its source writes after `dep.`, its manifest name, whether it was
/// fetched for a version requirement (`module.dbg.own-code`) or is a path
/// dependency, and its package-relative files.
#[derive(Clone, Deserialize)]
pub struct CaseDependency {
    pub key: String,
    pub name: String,
    pub fetched: bool,
    #[serde(rename = "files", deserialize_with = "sources")]
    sources: hd_project::MemorySources,
}

fn sources<'de, D: Deserializer<'de>>(from: D) -> Result<hd_project::MemorySources, D::Error> {
    let mut sources = hd_project::MemorySources::default();
    for (path, text) in Vec::<(String, String)>::deserialize(from)? {
        sources.insert(&path, &text);
    }
    Ok(sources)
}

fn wasm_target<'de, D: Deserializer<'de>>(from: D) -> Result<hd_driver::WasmTarget, D::Error> {
    let name = String::deserialize(from)?;
    hd_driver::WasmTarget::parse(&name)
        .ok_or_else(|| D::Error::custom(format!("unknown Wasm target `{name}`")))
}

fn engine<'de, D: Deserializer<'de>>(from: D) -> Result<hd_driver::EngineTarget, D::Error> {
    let name = String::deserialize(from)?;
    match &name[..] {
        "v8" => Ok(hd_driver::EngineTarget::V8),
        "wasmtime" => Ok(hd_driver::EngineTarget::Wasmtime),
        "browser" => Ok(hd_driver::EngineTarget::Browser),
        _ => Err(D::Error::custom(format!("unknown engine `{name}`"))),
    }
}

impl std::fmt::Debug for CaseDependency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaseDependency")
            .field("key", &self.key)
            .field("name", &self.name)
            .field("fetched", &self.fetched)
            .finish_non_exhaustive()
    }
}

impl Program {
    /// Reads valid hd with optional subject comments. Without a marker,
    /// the subject is the whole file.
    ///
    /// # Errors
    /// An invalid or empty subject marker.
    pub fn new(text: &str) -> Result<Self, String> {
        cases::program(text)
    }

    fn sources(&self) -> hd_project::MemorySources {
        let mut sources = hd_project::MemorySources::default();
        sources.insert(&self.main, &self.text);
        for (name, text) in &self.files {
            sources.insert(name, text);
        }
        sources
    }
}

/// The program of `p` built from `main` as `at`.
///
/// # Errors
/// The build reports diagnostics or writes no Wasm: what it reports.
pub fn program_wasm(p: &Program, at: Build) -> Result<Vec<u8>, String> {
    let built = builds::make(builds::Goal::Program, p, at);
    let refused = !built.diags.is_empty();
    match built.wasm {
        Some(wasm) if !refused => Ok(wasm),
        _ => Err(built.render()),
    }
}

/// The build a view shows: its engine target (`v8`, the default,
/// `wasmtime` or `browser`) and its level (`dev`, the default, or
/// `release`: the optimized pipeline and the release profile, as
/// `--release` builds). `std` builds the case as module `std.rt_tests.stage_case`
/// of the standard library, which may use the runtime modules
/// (`module.rt.std-only`); every view but `tests` reads it.
/// `checked` links the checked runtime (`docs/compiler/wasm.md`
/// §23.24), whose walks mark buffers, as checked conformance runs do.
/// `program` links from `pub fn main`, including the runtime helpers a
/// fixture build leaves out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Build {
    #[serde(deserialize_with = "engine")]
    pub target: hd_driver::EngineTarget,
    pub release: bool,
    pub std: bool,
    pub checked: bool,
    /// Link a complete program, runtime helpers included.
    pub program: bool,
    /// The `diagnostics`, `spans` and `fixed` views check the `tests:`
    /// blocks too, and the Wasm views show the test program, built as
    /// `hd test` builds it.
    pub tests: bool,
}

#[cfg(test)]
mod tests {
    use super::{Build, Program, parse, program_wasm, show};

    /// A `std` build links the case as std's module, so a program only std
    /// may write builds (#2324); the ordinary build refuses it.
    #[test]
    fn a_std_build_links_the_case_in_the_std_package() {
        const TEXT: &str = include_str!("stages/programs/std_only_use.hd");
        let case = Program::new(TEXT).expect("case");
        let ordinary = Build::default();
        let std = Build {
            std: true,
            ..ordinary
        };
        let refused = program_wasm(&case, ordinary).expect_err("only std may use it");
        assert!(refused.contains("std-only-use"), "{refused}");
        program_wasm(&case, std).expect("the std build links");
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
        let case = parse(text).unwrap();
        let (_, dev) = case.builds[0];
        let built = super::builds::make(super::builds::Goal::Emit, &case.program, dev);
        assert!(!built.diags.has_errors(), "{}", built.render());
        for view in ["tir", "own", "wat", "counts", "layout"] {
            let out = show(text, view).unwrap();
            assert!(out.contains("fn result()"), "{view}: {out}");
            assert!(!out.contains("pub fn answer()"), "{view}: {out}");
        }
    }
}
