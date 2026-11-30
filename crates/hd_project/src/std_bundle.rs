//! External std source archive shared by the build script and consumers.
//! Like a compiler's sysroot archive, this is data rather than linked code.
//! The build hashes sorted sources once; reading validates framing, not hashes.

use crate::file_skim::FileSkim;
use hd_base::{Hash128, StableHasher};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"HDSTD\0\0\x01";
const MANIFEST_MAGIC: &[u8; 8] = b"HDSTM\0\0\x01";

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
    encode_with(files, true)
}

/// Native ships the original source tree; only its build-time directory and
/// hashes belong in this file. Same framing and ordering as the web archive.
pub fn encode_manifest(files: &[(&str, &str)]) -> Result<Vec<u8>, &'static str> {
    encode_with(files, false)
}

fn encode_with(files: &[(&str, &str)], payload: bool) -> Result<Vec<u8>, &'static str> {
    let count = u32::try_from(files.len()).map_err(|_| "std bundle file count exceeds u32")?;
    // Native identity covers derived facts too, so changed skim output cannot
    // silently use an old manifest. Browser source stays compiler-independent.
    let mut hash = StableHasher::new(if payload {
        "std-sources"
    } else {
        "native-std-manifest"
    });
    let mut previous = None;
    for &(path, text) in files {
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
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 0_u64;
    for &(path, text) in files {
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
            FileSkim::of(text).write(&mut writer);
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
        for &(_, text) in files {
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
    let (manifest, mut reader, payload_end) = decode_directory(bytes, *MAGIC, |_| Ok(()))?;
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

pub fn decode_manifest(bytes: &[u8]) -> Result<Manifest<'_, Arc<FileSkim>>, &'static str> {
    let (manifest, reader, _) = decode_directory(bytes, *MANIFEST_MAGIC, |reader| {
        let len = usize::try_from(u32::from_le_bytes(reader.array()?))
            .map_err(|_| "std metadata exceeds address space")?;
        let bytes = reader.take(len)?;
        let mut metadata = hd_base::wire::Reader::new(bytes);
        let skim = FileSkim::read(&mut metadata);
        if !metadata.ok() || !metadata.at_end() {
            return Err("invalid std file metadata");
        }
        Ok(Arc::new(skim))
    })?;
    if !reader.0.is_empty() {
        return Err("unexpected native std manifest payload");
    }
    Ok(manifest)
}

fn decode_directory<'a, M>(
    bytes: &'a [u8],
    magic: [u8; 8],
    read_metadata: impl Fn(&mut Reader<'a>) -> Result<M, &'static str>,
) -> Result<(Manifest<'a, M>, Reader<'a>, u64), &'static str> {
    let mut reader = Reader(bytes);
    if reader.take(magic.len())? != magic {
        return Err("unknown std bundle format");
    }
    let hash = Hash128(u128::from_le_bytes(reader.array()?));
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
