//! The decoder of the manifest that std ships with (`hd_program::std_manifest`), on ones
//! that the writer makes (`selfhost/src/testkit/std_files.hd`).

use hd_program::std_manifest::decode_manifest;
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
