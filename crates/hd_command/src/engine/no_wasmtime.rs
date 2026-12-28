//! `wasmtime.rs` in a build without the `wasmtime` feature, whose stages run on
//! Node.

/// Why this build lacks the engine.
pub(crate) const UNAVAILABLE: Option<&str> = Some(MISSING);

const MISSING: &str = "this build of hd has no wasmtime engine; rebuild with `--features wasmtime`";

pub(crate) fn precompile_stage(_wasm: &[u8], _metered: bool) -> Result<Vec<u8>, String> {
    Err(MISSING.to_owned())
}
pub(crate) fn stage_key(_metered: bool) -> Result<hd_base::Hash128, String> {
    Err(MISSING.to_owned())
}
pub(crate) fn stage_runner(
    _images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    _unusable: fn(&str),
) -> std::sync::Arc<dyn hd_driver::selfhost::StageRunner> {
    unreachable!("ruled out: without Wasmtime the stages run on Node")
}
