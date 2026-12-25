use hd_base::StableHasher;
use hd_project::SourceSet;
use hd_project::std_bundle::{
    Kind, decode, decode_manifest, decode_skim, encode, encode_manifest, kind_of, manifest_identity,
};

#[test]
fn archive_preserves_all_std_paths_text_and_precomputed_identity() -> Result<(), &'static str> {
    let source = hd_testkit::std_library();
    let owned: Vec<_> = source
        .list()
        .into_iter()
        .filter(|file| file.path != hd_driver::ENTRY_PATH)
        .map(|file| {
            let text = source
                .text(&file.path)
                .ok_or("missing native std fixture")?;
            Ok((file.path, text))
        })
        .collect::<Result<_, &'static str>>()?;
    let files: Vec<_> = owned
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_ref()))
        .collect();
    let bytes = encode(&files)?;
    let decoded = decode(&bytes)?;
    assert_eq!(decoded.files, files);
    let mut expected = StableHasher::new("std-sources");
    for &(path, text) in &files {
        expected.str(path);
        expected.bytes(text.as_bytes());
    }
    assert_eq!(decoded.hash, expected.finish());
    assert_eq!(
        decoded.stamps,
        files
            .iter()
            .map(|(_, text)| hd_project::content_stamp(text.as_bytes()))
            .collect::<Vec<_>>()
    );
    // Decoder strings point into the caller's one read buffer, not copies.
    let range = bytes.as_ptr_range();
    for (path, text) in decoded.files {
        assert!(range.contains(&path.as_ptr()));
        assert!(range.contains(&text.as_ptr()));
    }
    Ok(())
}

#[test]
fn archive_rejects_every_truncation_and_extra_payload() -> Result<(), &'static str> {
    let bytes = encode(&[("a.hd", "é\n"), ("dir/b.hd", "")])?;
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end]).is_err(), "truncation at {end}");
    }
    let mut extra = bytes;
    extra.push(0);
    assert!(decode(&extra).is_err());
    assert!(decode(b"not a std bundle").is_err());
    Ok(())
}

#[test]
fn archive_rejects_invalid_path_sets_before_encoding() {
    for path in [
        "",
        "/a.hd",
        "../a.hd",
        "a/../b.hd",
        "./a.hd",
        "a//b.hd",
        "C:/a.hd",
        "a\\b.hd",
        "a\0.hd",
    ] {
        assert!(encode(&[(path, "")]).is_err(), "{path:?}");
    }
    assert!(encode(&[("b.hd", ""), ("a.hd", "")]).is_err());
    assert!(encode(&[("a.hd", ""), ("a.hd", "")]).is_err());
}

#[test]
fn archive_checks_wire_directory_and_utf8() -> Result<(), &'static str> {
    let original = encode(&[("a.hd", "text")])?;
    // Wire version, count, normalized path, UTF-8 path, payload start/length,
    // and UTF-8 body each fail independently. These offsets describe format
    // fields, not implementation-specific allocation or compiler behavior.
    for (at, replacement) in [
        (7, 2),
        (24, 255),
        (32, b'/'),
        (32, 255),
        (36, 1),
        (44, 255),
        (68, 255),
    ] {
        let mut bytes = original.clone();
        bytes[at] = replacement;
        assert!(decode(&bytes).is_err(), "mutated offset {at}");
    }
    // Offset+length overflow is rejected before any native index conversion.
    let mut overflow = encode(&[("a.hd", "a"), ("b.hd", "b")])?;
    overflow[44..52].copy_from_slice(&u64::MAX.to_le_bytes());
    overflow[76..84].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(decode(&overflow).is_err());
    Ok(())
}

#[test]
fn empty_archive_roundtrips_without_special_case() -> Result<(), &'static str> {
    assert!(decode(&encode(&[])?)?.files.is_empty());
    Ok(())
}

#[test]
fn build_emits_native_manifest_without_source_payload() -> Result<(), String> {
    let bytes = std::fs::read(hd_driver::DEV_STD_MANIFEST).map_err(|error| error.to_string())?;
    let manifest = decode_manifest(&bytes).map_err(str::to_owned)?;
    assert_eq!(manifest.hash, hd_driver::NATIVE_STD_HASH);
    hd_testkit::install_parser();
    let mut docs = 0;
    let mut source_bytes = 0;
    let mut documents = Vec::new();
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
        // The build script's skim is the one the stage gives.
        let text = std::str::from_utf8(&raw).map_err(|error| error.to_string())?;
        assert_eq!(
            decode_skim(&bytes[file.metadata.clone()])?,
            hd_testkit::file_skim(text),
            "{}",
            file.path
        );
        docs += raw.windows(2).filter(|window| *window == b"##").count();
    }
    // Exactly the files std's documentation includes ship as documents
    // (`cli.doc.include.std`); `option.md` is the first.
    assert!(documents.contains(&"option.md"), "{documents:?}");
    let listed = hd_testkit::std_library().list();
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

#[test]
fn manifest_rejects_truncations_extra_bytes_and_bundle_data() -> Result<(), &'static str> {
    let [a, b] = ["some source", "é"].map(hd_testkit::file_skim);
    let bytes = encode_manifest(
        &[
            ("a.hd", "some source", Some(&a)),
            ("b.hd", "é", Some(&b)),
            ("c.md", "A guide.", None),
        ],
        "1.2.3",
    )?;
    for end in 0..bytes.len() {
        assert!(decode_manifest(&bytes[..end]).is_err());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(decode_manifest(&extra).is_err());
    assert!(decode(&bytes).is_err());
    assert!(decode_manifest(&encode(&[("a.hd", "some source")])?).is_err());
    Ok(())
}

/// An included document has an empty metadata range and no skim, and
/// changes the manifest's identity as a source does.
#[test]
fn manifest_documents_carry_no_skim_and_count_in_its_identity() -> Result<(), &'static str> {
    let text = "## @include(\"a.md\")\n";
    let skim = hd_testkit::file_skim(text);
    let source = ("a.hd", text, Some(&skim));
    let bytes = encode_manifest(&[source, ("a.md", "Guide.", None)], "1.2.3")?;
    let manifest = decode_manifest(&bytes)?;
    let kinds: Vec<_> = manifest
        .files
        .iter()
        .map(|f| (f.path, kind_of(&f.metadata)))
        .collect();
    assert_eq!(kinds, [("a.hd", Kind::Source), ("a.md", Kind::Document)]);
    assert!(decode_skim(&bytes[manifest.files[0].metadata.clone()])?.doc_includes);
    let edited = encode_manifest(&[source, ("a.md", "Guide!", None)], "1.2.3")?;
    assert_ne!(decode_manifest(&edited)?.hash, manifest.hash);
    Ok(())
}

/// A manifest names the `hd` version that built it, read from its header
/// alone; the first format, with no version, still gives its identity.
#[test]
fn manifest_identity_names_the_building_version() -> Result<(), &'static str> {
    let skim = hd_testkit::file_skim("some source");
    let bytes = encode_manifest(&[("a.hd", "some source", Some(&skim))], "1.2.3")?;
    let hash = decode_manifest(&bytes)?.hash;
    assert_eq!(manifest_identity(&bytes), Some((hash, Some("1.2.3"))));
    // The first format: its own magic, and the directory right after the identity.
    let mut first = bytes[..24].to_vec();
    first[7] = 1;
    first.extend_from_slice(&bytes[24 + 4 + "1.2.3".len()..]);
    assert_eq!(manifest_identity(&first), Some((hash, None)));
    assert!(decode_manifest(&first).is_err());
    assert_eq!(manifest_identity(&encode(&[("a.hd", "x")])?), None);
    assert_eq!(manifest_identity(&bytes[..20]), None);
    Ok(())
}
