//! External std source archive shared by the build script and consumers.
//! Like a compiler's sysroot archive, this is data rather than linked code.
//! The build hashes sorted sources once; reading validates framing, not hashes.

use crate::file_skim::FileSkim;
use hd_base::{Hash128, StableHasher};
use std::ops::Range;

const MAGIC: &[u8; 8] = b"HDSTD\0\0\x01";
/// A native manifest records, after its identity, the release version of
/// the `hd` that built it. The first format, `MANIFEST_MAGIC_V1`, has none.
const MANIFEST_MAGIC: &[u8; 8] = b"HDSTM\0\0\x02";
const MANIFEST_MAGIC_V1: &[u8; 8] = b"HDSTM\0\0\x01";

/// What a native manifest entry holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A module source, with its skim as its metadata.
    Source,
    /// A file a std documentation comment includes
    /// (`cli.doc.include.std`): no skim, and empty metadata.
    Document,
}

/// A native manifest entry's metadata: a source's skim never encodes empty.
/// cost: O(1).
#[must_use]
pub fn kind_of(metadata: &Range<usize>) -> Kind {
    if metadata.is_empty() {
        Kind::Document
    } else {
        Kind::Source
    }
}

#[derive(Debug)]
pub struct ManifestFile<'a, M = ()> {
    pub path: &'a str,
    pub size: u64,
    pub stamp: Hash128,
    pub metadata: M,
}

#[derive(Debug)]
pub struct Manifest<'a, M = ()> {
    pub hash: Hash128,
    pub files: Vec<ManifestFile<'a, M>>,
}

/// Borrowed paths and texts keep decoding independent of filesystem or browser
/// policy. The caller owns the bundle bytes for this view's lifetime.
#[derive(Debug)]
pub struct Bundle<'a> {
    pub hash: Hash128,
    pub files: Vec<(&'a str, &'a str)>,
    /// One build-time content stamp per file, in the same manifest order.
    pub stamps: Vec<Hash128>,
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.bytes().any(|b| matches!(b, b'\\' | b':' | 0))
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

/// Input is in the source set's canonical path order. The wire directory holds
/// path length, path, payload offset, payload length and content stamp,
/// all little endian. Per-file stamps avoid rehashing during source loading.
/// cost: O(B+P+F) time and O(B+P+F) output for text bytes B, path bytes P,
/// files F. No sorting, recursive traversal or per-file process.
pub fn encode(files: &[(&str, &str)]) -> Result<Vec<u8>, &'static str> {
    let sources: Vec<_> = files
        .iter()
        .map(|&(path, text)| (path, text, None))
        .collect();
    encode_with(&sources, None)
}

/// Native ships the original source tree; only its build-time directory and
/// hashes belong in this file. Same framing and ordering as the web archive.
/// Sources and included documents share one sorted directory, so each is
/// found, read and verified one way. A source comes with its skim, which a
/// document has none of ([`Kind`]). `version` is the release version of
/// the `hd` that builds it, which a compiler it does not match names
/// (`cli.command.std-version`).
pub fn encode_manifest(
    files: &[(&str, &str, Option<&FileSkim>)],
    version: &str,
) -> Result<Vec<u8>, &'static str> {
    encode_with(files, Some(version))
}

/// A manifest has a `version`; the browser bundle, its payload instead.
fn encode_with(
    files: &[(&str, &str, Option<&FileSkim>)],
    version: Option<&str>,
) -> Result<Vec<u8>, &'static str> {
    let payload = version.is_none();
    let count = u32::try_from(files.len()).map_err(|_| "std bundle file count exceeds u32")?;
    // Native identity covers derived facts too, so changed skim output cannot
    // silently use an old manifest. Browser source stays compiler-independent.
    let mut hash = StableHasher::new(if payload {
        "std-sources"
    } else {
        "native-std-manifest"
    });
    let mut previous = None;
    for &(path, text, _) in files {
        if !valid_path(path) || previous.is_some_and(|p| p >= path) {
            return Err("std bundle paths must be normalized, unique and sorted");
        }
        u32::try_from(path.len()).map_err(|_| "std bundle path length exceeds u32")?;
        hash.str(path);
        hash.bytes(text.as_bytes());
        previous = Some(path);
    }
    let mut out = Vec::new();
    out.extend_from_slice(if payload { MAGIC } else { MANIFEST_MAGIC });
    out.extend_from_slice(&hash.finish().0.to_le_bytes());
    if let Some(version) = version {
        let len = u32::try_from(version.len()).map_err(|_| "std manifest version exceeds u32")?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(version.as_bytes());
    }
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 0_u64;
    for &(path, text, skim) in files {
        // ruled out: the first pass checked each path's u32 wire length.
        let len = u32::try_from(path.len()).map_err(|_| "std bundle path length exceeds u32")?;
        let text_len =
            u64::try_from(text.len()).map_err(|_| "std bundle text length exceeds u64")?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&text_len.to_le_bytes());
        let mut stamp = StableHasher::new("source-content-stamp");
        stamp.bytes(text.as_bytes());
        out.extend_from_slice(&stamp.finish().0.to_le_bytes());
        if !payload {
            let mut writer = hd_base::wire::Writer::default();
            if let Some(skim) = skim {
                skim.write(&mut writer);
            }
            let len =
                u32::try_from(writer.bytes.len()).map_err(|_| "std file metadata exceeds u32")?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&writer.bytes);
            hash.u32(len);
            hash.bytes(&writer.bytes);
        }
        offset = offset
            .checked_add(text_len)
            .ok_or("std bundle payload exceeds u64")?;
    }
    if payload {
        for &(_, text, _) in files {
            out.extend_from_slice(text.as_bytes());
        }
    }
    out[8..24].copy_from_slice(&hash.finish().0.to_le_bytes());
    Ok(out)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let (head, tail) = self.0.split_at_checked(len).ok_or("truncated std bundle")?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], &'static str> {
        self.take(N)?
            .try_into()
            .map_err(|_| "truncated std bundle integer")
    }
}

/// Decode only once when the host supplies std. Borrow all strings and trust
/// the build-time content identity; installation verifies downloaded bytes.
/// cost: O(B+P+F) validation, O(F) directory storage, no text copies or hashing.
pub fn decode(bytes: &[u8]) -> Result<Bundle<'_>, &'static str> {
    let (hash, reader) = header(bytes, *MAGIC)?;
    let (manifest, mut reader, payload_end) = decode_directory(reader, hash, |_| Ok(()))?;
    if u64::try_from(reader.0.len()).map_err(|_| "std bundle exceeds u64")? != payload_end {
        return Err("std bundle payload length mismatch");
    }
    let mut files = Vec::new();
    let mut stamps = Vec::new();
    for entry in manifest.files {
        let len =
            usize::try_from(entry.size).map_err(|_| "std bundle text exceeds address space")?;
        let text =
            std::str::from_utf8(reader.take(len)?).map_err(|_| "invalid std bundle text UTF-8")?;
        files.push((entry.path, text));
        stamps.push(entry.stamp);
    }
    Ok(Bundle {
        hash: manifest.hash,
        files,
        stamps,
    })
}

/// A native manifest's identity and the release version of the `hd` that
/// built it, read from the header alone, so a compiler can name both for a
/// manifest it cannot otherwise read. A first-format manifest has no
/// version; bytes that are no manifest give `None`.
/// cost: O(1) reads of the fixed header and the version's bytes.
#[must_use]
pub fn manifest_identity(bytes: &[u8]) -> Option<(Hash128, Option<&str>)> {
    if let Ok((hash, _)) = header(bytes, *MANIFEST_MAGIC_V1) {
        return Some((hash, None));
    }
    let (hash, mut reader) = header(bytes, *MANIFEST_MAGIC).ok()?;
    Some((hash, Some(version(&mut reader).ok()?)))
}

/// A native manifest's directory, each file's metadata given as its byte
/// range in `bytes` for [`decode_skim`], empty for a document ([`kind_of`]).
/// Framing is validated here; a skim is decoded only when its reader asks
/// for it.
/// cost: O(P+F) for path bytes P and files F; no skim is decoded.
pub fn decode_manifest(bytes: &[u8]) -> Result<Manifest<'_, Range<usize>>, &'static str> {
    let (hash, mut reader) = header(bytes, *MANIFEST_MAGIC)?;
    version(&mut reader)?;
    let (manifest, reader, _) = decode_directory(reader, hash, |reader| {
        let len = usize::try_from(u32::from_le_bytes(reader.array()?))
            .map_err(|_| "std metadata exceeds address space")?;
        let start = bytes.len() - reader.0.len();
        reader.take(len)?;
        Ok(start..start + len)
    })?;
    if !reader.0.is_empty() {
        return Err("unexpected native std manifest payload");
    }
    Ok(manifest)
}

/// One file's skim from its manifest metadata bytes (a
/// [`decode_manifest`] range), so a reader decodes only the skims it uses.
/// cost: O(metadata bytes) for this file alone.
pub fn decode_skim(bytes: &[u8]) -> Result<FileSkim, &'static str> {
    let mut metadata = hd_base::wire::Reader::new(bytes);
    let skim = FileSkim::read(&mut metadata);
    if !metadata.ok() || !metadata.at_end() {
        return Err("invalid std file metadata");
    }
    Ok(skim)
}

/// The identity after `magic`, and a reader of the rest.
fn header(bytes: &[u8], magic: [u8; 8]) -> Result<(Hash128, Reader<'_>), &'static str> {
    let mut reader = Reader(bytes);
    if reader.take(magic.len())? != magic {
        return Err("unknown std bundle format");
    }
    let hash = Hash128(u128::from_le_bytes(reader.array()?));
    Ok((hash, reader))
}

/// A manifest's version of the `hd` that built it.
fn version<'a>(reader: &mut Reader<'a>) -> Result<&'a str, &'static str> {
    let len = usize::try_from(u32::from_le_bytes(reader.array()?))
        .map_err(|_| "std manifest version exceeds address space")?;
    std::str::from_utf8(reader.take(len)?).map_err(|_| "invalid std manifest version UTF-8")
}

fn decode_directory<'a, M>(
    mut reader: Reader<'a>,
    hash: Hash128,
    read_metadata: impl Fn(&mut Reader<'a>) -> Result<M, &'static str>,
) -> Result<(Manifest<'a, M>, Reader<'a>, u64), &'static str> {
    let count = u32::from_le_bytes(reader.array()?);
    // Each directory entry needs at least 36 framing bytes. Check before
    // reading entries; never reserve memory from an unchecked wire count.
    if u64::from(count) > (reader.0.len() / 36) as u64 {
        return Err("truncated std bundle directory");
    }
    let mut entries = Vec::new();
    let mut previous = None;
    let mut payload_end = 0_u64;
    for _ in 0..count {
        let path_len = usize::try_from(u32::from_le_bytes(reader.array()?))
            .map_err(|_| "std bundle path exceeds address space")?;
        let path = std::str::from_utf8(reader.take(path_len)?)
            .map_err(|_| "invalid std bundle path UTF-8")?;
        if !valid_path(path) || previous.is_some_and(|p| p >= path) {
            return Err("std bundle paths must be normalized, unique and sorted");
        }
        let offset = u64::from_le_bytes(reader.array()?);
        let len = u64::from_le_bytes(reader.array()?);
        let stamp = Hash128(u128::from_le_bytes(reader.array()?));
        let metadata = read_metadata(&mut reader)?;
        if offset != payload_end {
            return Err("std bundle payload ranges must be contiguous");
        }
        payload_end = offset
            .checked_add(len)
            .ok_or("std bundle payload range overflow")?;
        entries.push(ManifestFile {
            path,
            size: len,
            stamp,
            metadata,
        });
        previous = Some(path);
    }
    Ok((
        Manifest {
            hash,
            files: entries,
        },
        reader,
        payload_end,
    ))
}
