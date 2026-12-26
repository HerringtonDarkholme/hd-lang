use hd_base::StableHasher;
use hd_project::SourceSet;
use hd_project::std_bundle::{
    Kind, decode, decode_manifest, decode_skim, kind_of, manifest_identity,
};
use hd_testkit::std_archive;

#[test]
fn the_bundle_has_the_identity_and_stamps_of_its_texts() -> Result<(), String> {
    let bytes = std::fs::read(hd_driver::DEV_STD_BUNDLE).map_err(|error| error.to_string())?;
    let decoded = decode(&bytes)?;
    let mut expected = StableHasher::new("std-sources");
    for &(path, text) in &decoded.files {
        expected.str(path);
        expected.bytes(text.as_bytes());
    }
    assert_eq!(decoded.hash, expected.finish());
    assert_eq!(decoded.hash, hd_driver::BROWSER_STD_HASH);
    let stamp = |(_, text): &(&str, &str)| hd_project::content_stamp(text.as_bytes());
    assert_eq!(
        decoded.stamps,
        decoded.files.iter().map(stamp).collect::<Vec<_>>()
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
fn archive_rejects_every_truncation_and_extra_payload() {
    let bytes = std_archive(&[("a.hd", "é\n"), ("dir/b.hd", "")], None);
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end]).is_err(), "truncation at {end}");
    }
    let mut extra = bytes;
    extra.push(0);
    assert!(decode(&extra).is_err());
    assert!(decode(b"not a std bundle").is_err());
}

#[test]
fn archive_rejects_invalid_path_sets() {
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
        assert!(
            decode(&std_archive(&[(path, "")], None)).is_err(),
            "{path:?}"
        );
    }
    for files in [["b.hd", "a.hd"], ["a.hd", "a.hd"]] {
        let bytes = std_archive(&files.map(|path| (path, "")), None);
        assert!(decode(&bytes).is_err(), "{files:?}");
    }
}

#[test]
fn archive_checks_wire_directory_and_utf8() {
    let original = std_archive(&[("a.hd", "text")], None);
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
    let mut overflow = std_archive(&[("a.hd", "a"), ("b.hd", "b")], None);
    overflow[44..52].copy_from_slice(&u64::MAX.to_le_bytes());
    overflow[76..84].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(decode(&overflow).is_err());
}

#[test]
fn empty_archive_roundtrips_without_special_case() -> Result<(), &'static str> {
    assert!(decode(&std_archive(&[], None))?.files.is_empty());
    Ok(())
}

#[test]
fn the_native_manifest_describes_each_file_without_its_text() -> Result<(), String> {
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
        // The manifest's skim is the one the stage gives.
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
fn manifest_rejects_truncations_extra_bytes_and_bundle_data() {
    let files = [("a.hd", "some source"), ("b.hd", "é"), ("c.md", "A guide.")];
    let bytes = std_archive(&files, Some("1.2.3"));
    for end in 0..bytes.len() {
        assert!(decode_manifest(&bytes[..end]).is_err());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(decode_manifest(&extra).is_err());
    assert!(decode(&bytes).is_err());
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
    assert!(decode_skim(&bytes[manifest.files[0].metadata.clone()])?.doc_includes);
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

type NormalToken = (hd_syntax::TokenKind, String, (usize, usize));

/// The tokens of `source` outside its `tests:` blocks, by its parse, each
/// with its line and column.
fn normal_tokens(source: &str) -> Vec<NormalToken> {
    let parsed = hd_testkit::parse(source.as_bytes());
    assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
    let items = parsed.tree.root().children();
    items
        .filter(|node| node.kind() != hd_syntax::SyntaxKind::TestsBlock)
        .flat_map(|node| node.first_token().idx()..=node.last_token().idx())
        .map(|token| {
            let start = parsed.tokens.start[token] as usize;
            let text = &source[start..parsed.tokens.end[token] as usize];
            let place = parsed.line_column(source, start);
            (parsed.tokens.kind[token], text.to_owned(), place)
        })
        .collect()
}

/// The browser's bundle holds every token of std outside its test blocks and
/// the lines it marks as native, on its line and column, and no comment.
#[test]
fn the_browser_bundle_retains_every_normal_token() -> Result<(), String> {
    hd_testkit::install_parser();
    let bundle = std::fs::read(hd_driver::DEV_STD_BUNDLE).map_err(|error| error.to_string())?;
    let sources = hd_testkit::std_library();
    let (mut removed, mut native) = (0, 0);
    for (path, bundled) in decode(&bundle)?.files {
        let source = sources.text(path).ok_or_else(|| format!("no {path}"))?;
        // Found here by the text of each line, not by its tokens.
        let kept: String = source
            .split_inclusive('\n')
            .filter(|line| !line.trim_end().ends_with(" # not in the browser build"))
            .collect();
        native += source.len() - kept.len();
        assert_eq!(normal_tokens(&kept), normal_tokens(bundled), "{path}");
        let tokens = hd_testkit::lex(bundled.as_bytes()).tokens;
        assert_eq!(
            tokens.line_start.len(),
            hd_testkit::lex(kept.as_bytes()).tokens.line_start.len(),
            "{path}"
        );
        assert!(tokens.com_kind.is_empty(), "{path}");
        let has_tests = hd_testkit::file_skim(bundled).has_tests_block;
        assert!(!has_tests, "{path}");
        removed += source.len() - bundled.len();
    }
    assert!(removed > 0, "std has no comment");
    assert!(native > 0, "std marks no line as native");
    Ok(())
}
