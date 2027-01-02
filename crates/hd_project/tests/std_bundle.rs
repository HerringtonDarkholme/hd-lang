//! The decoder of the manifest that std ships with (`hd_project::std_bundle`), on ones
//! that the writer makes (`selfhost/src/testkit/std_files.hd`).

use hd_project::std_bundle::{Kind, decode_manifest, kind_of, manifest_identity};
use hd_testkit::builds::std_archive;

#[test]
fn a_manifest_rejects_invalid_path_sets() {
    let read = |paths: &[&str]| {
        let files: Vec<_> = paths.iter().map(|path| (*path, "")).collect();
        decode_manifest(&std_archive(&files, Some("1.2.3"))).map(|manifest| manifest.files.len())
    };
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
        assert!(read(&[path]).is_err(), "{path:?}");
    }
    for files in [["b.hd", "a.hd"], ["a.hd", "a.hd"]] {
        assert!(read(&files).is_err(), "{files:?}");
    }
    assert_eq!(read(&["a.hd", "b.hd"]), Ok(2));
    assert_eq!(read(&[]), Ok(0));
}

#[test]
fn a_manifest_checks_its_directory_and_utf8() {
    // With no version a manifest's directory begins after the version's
    // length, so the offsets below are of format fields alone: wire version,
    // version length, count, path, payload start and the skim's length.
    let original = std_archive(&[("a.hd", "text")], Some(""));
    assert!(decode_manifest(&original).is_ok());
    for (at, replacement) in [
        (7, 3),
        (24, 255),
        (28, 255),
        (36, b'/'),
        (36, 255),
        (40, 1),
        (72, 255),
    ] {
        let mut bytes = original.clone();
        bytes[at] = replacement;
        assert!(decode_manifest(&bytes).is_err(), "mutated offset {at}");
    }
    // Offset+length overflow is rejected before any index conversion.
    let mut overflow = original;
    overflow[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
    overflow[48..56].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(decode_manifest(&overflow).is_err());
}

#[test]
fn manifest_rejects_truncations_extra_bytes_and_bundle_data() {
    let files = [("a.hd", "some source"), ("b.hd", "é"), ("c.md", "A guide.")];
    let bytes = std_archive(&files, Some("1.2.3"));
    for end in 0..bytes.len() {
        assert!(decode_manifest(&bytes[..end]).is_err());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(decode_manifest(&extra).is_err());
    assert!(decode_manifest(&std_archive(&[("a.hd", "some source")], None)).is_err());
}

/// An included document has an empty metadata range and no skim.
#[test]
fn manifest_documents_carry_no_skim() -> Result<(), &'static str> {
    let files = [("a.hd", "## @include(\"a.md\")\n"), ("a.md", "Guide.")];
    let bytes = std_archive(&files, Some("1.2.3"));
    let manifest = decode_manifest(&bytes)?;
    let kinds: Vec<_> = manifest
        .files
        .iter()
        .map(|f| (f.path, kind_of(&f.metadata)))
        .collect();
    assert_eq!(kinds, [("a.hd", Kind::Source), ("a.md", Kind::Document)]);
    Ok(())
}

/// A manifest names the `hd` version that built it, read from its header
/// alone; the first format, with no version, still gives its identity.
#[test]
fn manifest_identity_names_the_building_version() -> Result<(), &'static str> {
    let bytes = std_archive(&[("a.hd", "some source")], Some("1.2.3"));
    let hash = decode_manifest(&bytes)?.hash;
    assert_eq!(manifest_identity(&bytes), Some((hash, Some("1.2.3"))));
    // The first format: its own magic, and the directory right after the identity.
    let mut first = bytes[..24].to_vec();
    first[7] = 1;
    first.extend_from_slice(&bytes[24 + 4 + "1.2.3".len()..]);
    assert_eq!(manifest_identity(&first), Some((hash, None)));
    assert!(decode_manifest(&first).is_err());
    assert_eq!(
        manifest_identity(&std_archive(&[("a.hd", "x")], None)),
        None
    );
    assert_eq!(manifest_identity(&bytes[..20]), None);
    // The release's program leaves the version to the compiler's build.
    let unnamed = std_archive(&[("a.hd", "some source")], Some(""));
    let named = hd_project::std_bundle::with_version(&unnamed, "1.2.3");
    assert_eq!(named[24..], bytes[24..]);
    assert_eq!(named[..24], unnamed[..24]);
    Ok(())
}
