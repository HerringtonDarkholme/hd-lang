//! The std that this crate is built with (`build.rs`): its manifest says what std's
//! files hold.

use hd_project::SourceSet as _;
use hd_project::deps::stdlib::StdSources;
use hd_project::std_bundle::{Kind, decode_manifest, kind_of};
use hd_testkit::builds::std_archive;

#[test]
fn the_native_manifest_describes_each_file_without_its_text() -> Result<(), String> {
    let bytes = std::fs::read(hd_driver::DEV_STD_MANIFEST).map_err(|error| error.to_string())?;
    let manifest = decode_manifest(&bytes).map_err(str::to_owned)?;
    assert_eq!(manifest.hash, hd_driver::NATIVE_STD_HASH);
    let mut docs = 0;
    let mut source_bytes = 0;
    let mut documents = Vec::new();
    let mut sources = Vec::new();
    let mut skims = Vec::new();
    for file in manifest.files {
        let raw = std::fs::read(std::path::Path::new(hd_driver::DEV_STD_ROOT).join(file.path))
            .map_err(|error| error.to_string())?;
        assert_eq!(file.size, raw.len() as u64);
        source_bytes += raw.len();
        assert_eq!(file.stamp, hd_project::content_stamp(&raw));
        if kind_of(&file.metadata) == Kind::Document {
            documents.push(file.path);
            continue;
        }
        docs += raw.windows(2).filter(|window| *window == b"##").count();
        sources.push((
            file.path,
            String::from_utf8(raw).map_err(|error| error.to_string())?,
        ));
        skims.push(file.metadata);
    }
    // Each skim is the one that the stage gives.
    let given: Vec<_> = sources.iter().map(|(p, t)| (*p, t.as_str())).collect();
    let fresh = std_archive(&given, Some(""));
    let again = decode_manifest(&fresh).map_err(str::to_owned)?;
    assert_eq!(again.files.len(), skims.len());
    for (file, kept) in again.files.iter().zip(skims) {
        let skim = &fresh[file.metadata.clone()];
        assert!(bytes[kept] == *skim, "{}", file.path);
    }
    // Exactly the files std's documentation includes ship as documents
    // (`cli.doc.include.std`); `option.md` is the first.
    assert!(documents.contains(&"option.md"), "{documents:?}");
    let listed = StdSources::open(
        hd_driver::DEV_STD_ROOT.as_ref(),
        hd_driver::DEV_STD_MANIFEST.as_ref(),
        hd_driver::NATIVE_STD_HASH,
        env!("CARGO_PKG_VERSION"),
        "set HD_STD",
    )?
    .list();
    assert!(
        documents
            .iter()
            .all(|path| listed.iter().all(|e| e.path != *path)),
        "a document is no std module"
    );
    assert!(docs > 1000);
    assert!(
        bytes.len() < source_bytes,
        "the native manifest contains no source payload"
    );
    Ok(())
}
