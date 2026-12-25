//! The hashes of `hd.sum`, computed here from their rules, so a test does
//! not take the stage's word for them (`selfhost/src/deps/sum.hd`).

use std::fmt::Write as _;

use hd_base::SliceSort as _;
use sha2::{Digest as _, Sha256};

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The tree hash of files given by path and content (`cli.sum.summary`,
/// `cli.sum.hash`): `h1:` and the Base64 SHA-256 of the summary, one line
/// per file in path order with its SHA-256 in lowercase hexadecimal, two
/// spaces, and its path.
#[must_use]
pub fn summary_hash(files: &[(String, Vec<u8>)]) -> String {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_stable_by(|a, b| a.0.cmp(&b.0));
    let mut summary = Sha256::new();
    for (path, content) in sorted {
        let mut line = String::with_capacity(path.len() + 67);
        for b in Sha256::digest(content) {
            let _ = write!(line, "{b:02x}");
        }
        let _ = writeln!(line, "  {path}");
        summary.update(line.as_bytes());
    }
    format!("h1:{}", base64(&summary.finalize()))
}
