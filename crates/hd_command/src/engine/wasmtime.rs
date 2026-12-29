//! What only Wasmtime does: the compiler's own stages run on it, whatever
//! engine runs the user's program. `no_wasmtime.rs` has the same items for a
//! build without it; `engine.rs` picks one.

/// Why this build lacks the engine: nothing, it has it.
pub(crate) const UNAVAILABLE: Option<&str> = None;

/// The image of a stage, which [`stage_runner`] loads; its code counts what it
/// runs when `metered`.
pub(crate) fn precompile_stage(wasm: &[u8], metered: bool) -> Result<Vec<u8>, String> {
    hd_run_wasmtime::precompile_stage(wasm, crate::default_jobs(), metered)
}
/// The key of a stage's image ([`precompile_stage`]).
pub(crate) fn stage_key(metered: bool) -> Result<hd_base::Hash128, String> {
    hd_run_wasmtime::stage_key(metered)
}

/// The runner of `images`; `unusable` hears why one cannot be made or loaded.
pub(crate) fn stage_runner(
    images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    unusable: fn(&str),
) -> std::sync::Arc<dyn hd_driver::selfhost::StageRunner> {
    let images = images.into_iter().map(|(program, image)| {
        let hash = image.hash;
        let file: hd_stages_wasmtime::File = Box::new(move || image.file());
        (program, hash, file)
    });
    std::sync::Arc::new(hd_stages_wasmtime::Stages::new(images.collect(), unusable))
}
