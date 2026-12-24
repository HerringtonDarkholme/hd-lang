# Test data of `selfhost/src/unicode`

| File | Source | License |
| --- | --- | --- |
| `normalization.txt` | Unicode's `NormalizationTest-18.0.0.txt` (Unicode Character Database 18.0.0, as vendored by the `icu_normalizer` 2.4.0 crate), cut to its data lines by `hd run generate-selfhost-unicode` in `tools/`; its header keeps the file's copyright notice | © 2026 Unicode®, Inc., under the [Unicode License v3](https://www.unicode.org/license.txt) |
| `unicode-scalars.txt` | the answers of the `unicode-ident` and `unicode-normalization` crates and of Rust's `char::is_alphanumeric` for every scalar value, written by `HD_BLESS=1 cargo test -p hd_syntax --test all unicode_fixture` | this repository's license |
