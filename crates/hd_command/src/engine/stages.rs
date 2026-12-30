//! The images of the compiler's stages on hd's own engine, and what runs them.

/// The image of a stage, which [`stage_runner`] loads; its code counts what it
/// runs when `metered`.
pub(crate) fn precompile_stage(wasm: &[u8], metered: bool) -> Result<Vec<u8>, String> {
    hd_host::precompile_stage(wasm, crate::default_jobs(), metered)
}
/// The key of a stage's image ([`precompile_stage`]).
pub(crate) fn stage_key(metered: bool) -> Result<hd_base::Hash128, String> {
    hd_host::stage_key(metered)
}

/// Has the engine keep the code of its own stage, which makes QBE's input, beside
/// the images of the compiler's.
pub(crate) fn keep_own() {
    hd_host::keep_stage(hd_host::StageFiles {
        find: crate::selfhost::found,
        keep: crate::selfhost::keep_image,
    });
}

/// The runner of `images`; `unusable` hears why one cannot be made or loaded.
pub(crate) fn stage_runner(
    images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    unusable: fn(&str),
) -> std::sync::Arc<dyn hd_driver::selfhost::StageRunner> {
    let images = images.into_iter().map(|(program, image)| {
        let hash = image.hash;
        let file: hd_stages_native::File = Box::new(move || image.file());
        (program, hash, file)
    });
    std::sync::Arc::new(hd_stages_native::Stages::new(images.collect(), unusable))
}
