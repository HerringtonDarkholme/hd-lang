//! Native artifacts keep hd's metadata after the engine's native image:
//! startup sections first, then cold debug/position sections, with both
//! lengths in a fixed 40-byte tail so startup does one read of the first part
//! and panic/profile symbolization does one read of both.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use hd_base::Hash128;

/// The last bytes of an image: machine code of hd's own engine
/// (`crates/hd_engine`), with split startup/cold metadata lengths in the tail.
const MAGIC: &[u8; 8] = b"HDNATIV2";

/// Older native artifact magics that this build no longer runs.
const OLD_MAGICS: &[[u8; 8]] = &[*b"HDCWASM1", *b"HDNATIV1"];

/// `[key: 16][startup_len: 8][cold_len: 8][magic: 8]`.
const TAIL: usize = 40;

/// An open native image and the hd startup metadata that describes that same
/// file. Cold debug/position sections (`hd.code.starts`, `hd.lines`,
/// `hd.positions`, `hd.names`, `name`) stay on disk until
/// [`Native::full_metadata`] is requested (on a panic trace or profile).
/// Holding the file also lets a running installation survive replacement.
pub struct Native {
    from: Source,
    pub metadata: Vec<u8>,
    pub summary: crate::imports::StartupSummary,
    pub key: Hash128,
    base_offset: u64,
    image_len: u64,
    meta_start: u64,
    startup_len: u64,
    cold_len: u64,
}

/// Where the image is: in a file, which stays open, or in memory, where hd's own
/// code generation made it (`selfhost/src/native`).
pub enum Source {
    File(File),
    Memory(Vec<u8>),
}

impl Native {
    /// Reads only the 40-byte fixed tail and validates the magic and metadata
    /// bounds, returning the artifact key without reading or parsing metadata.
    ///
    /// cost: one open, one seek, one 40-byte read, zero heap allocations.
    pub fn open_key(path: &Path) -> Result<Hash128, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let (_, key, _, _) = read_tail_in(&mut file, 0, len)?;
        Ok(key)
    }

    /// Reads the fixed tail and the startup metadata prefix in one read,
    /// leaving cold panic-position and symbol sections on disk.
    ///
    /// cost: one open, two seeks, two reads (40-byte tail + startup metadata).
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
            };
            options.access_mode(FILE_GENERIC_READ | FILE_GENERIC_EXECUTE);
        }
        let file = options.open(path).map_err(|e| e.to_string())?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        Self::open_range(file, 0, len)
    }

    /// Opens a native image embedded inside `file` at `[base_offset..base_offset + len)`.
    ///
    /// cost: two seeks and two reads (40-byte tail + startup metadata), leaving
    /// cold panic-position and symbol sections on disk.
    pub fn open_range(mut file: File, base_offset: u64, len: u64) -> Result<Self, String> {
        let (meta_start, key, startup_len, cold_len) = read_tail_in(&mut file, base_offset, len)?;
        let metadata = read_range(&mut file, meta_start, startup_len)?;
        let summary = crate::imports::validate_startup_metadata(&metadata)?;
        Ok(Self {
            from: Source::File(file),
            metadata,
            summary,
            key,
            base_offset,
            image_len: len,
            meta_start,
            startup_len,
            cold_len,
        })
    }

    /// The image in `bytes`, which a file [`Native::open`] takes would hold.
    ///
    /// cost: one copy of the startup metadata.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        let parts = parse_bytes(&bytes)?;
        let (key, metadata) = (parts.key, parts.startup.to_vec());
        let summary = crate::imports::validate_startup_metadata(&metadata)?;
        Ok(Self {
            key,
            summary,
            base_offset: 0,
            image_len: bytes.len() as u64,
            meta_start: parts.code.len() as u64,
            startup_len: metadata.len() as u64,
            cold_len: parts.cold.len() as u64,
            metadata,
            from: Source::Memory(bytes),
        })
    }

    /// File offset where the embedded native image starts (0 for standalone `.native` files).
    #[must_use]
    pub fn offset(&self) -> u64 {
        self.base_offset
    }

    /// Total length in bytes of the native image region (code + metadata + 40-byte tail).
    #[must_use]
    pub fn len(&self) -> u64 {
        self.image_len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.image_len == 0
    }

    /// Reads the complete metadata projection (startup + cold debug/position
    /// sections) from the underlying file in one read.
    pub fn full_metadata(&self) -> Result<Vec<u8>, String> {
        let len = self.startup_len + self.cold_len;
        match &self.from {
            Source::File(file) => {
                let mut file = file.try_clone().map_err(|e| e.to_string())?;
                read_range(&mut file, self.meta_start, len)
            }
            Source::Memory(bytes) => {
                let start = usize::try_from(self.meta_start).map_err(|e| e.to_string())?;
                Ok(bytes[start..bytes.len() - TAIL].to_vec())
            }
        }
    }

    /// The same image that supplied the metadata.
    #[must_use]
    pub fn source(&self) -> &Source {
        &self.from
    }

    /// [`Native::source`], for who needs no more of the image.
    #[must_use]
    pub fn into_source(self) -> Source {
        self.from
    }

    /// A handle to the file of an image that is in one.
    pub fn file(&self) -> Result<File, String> {
        match &self.from {
            Source::File(file) => file.try_clone().map_err(|e| e.to_string()),
            Source::Memory(_) => Err("the image is in no file".into()),
        }
    }
}

fn read_range(file: &mut File, start: u64, len: u64) -> Result<Vec<u8>, String> {
    let len = usize::try_from(len).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|e| e.to_string())?;
    buf.resize(len, 0);
    file.seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut buf))
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

fn parse_tail(tail: &[u8; TAIL], len: u64) -> Result<(u64, Hash128, u64, u64), String> {
    if OLD_MAGICS.iter().any(|magic| tail[32..] == *magic) {
        return Err("an older hd made this native artifact".into());
    }
    if tail[32..] != *MAGIC {
        return Err("not an hd native artifact".into());
    }
    let key = Hash128(u128::from_le_bytes(
        tail[..16].try_into().map_err(|_| "invalid native key")?,
    ));
    let startup_len = u64::from_le_bytes(
        tail[16..24]
            .try_into()
            .map_err(|_| "invalid native metadata size")?,
    );
    let cold_len = u64::from_le_bytes(
        tail[24..32]
            .try_into()
            .map_err(|_| "invalid native cold metadata size")?,
    );
    let total = startup_len
        .checked_add(cold_len)
        .ok_or("native metadata size overflows")?;
    let rel_start = len
        .checked_sub(TAIL as u64)
        .and_then(|end| end.checked_sub(total))
        .ok_or("native metadata extends before the image")?;
    if rel_start == 0 {
        return Err("native artifact has no code image".into());
    }
    Ok((rel_start, key, startup_len, cold_len))
}

fn read_tail_in(
    file: &mut File,
    base_offset: u64,
    len: u64,
) -> Result<(u64, Hash128, u64, u64), String> {
    let tail_offset = len
        .checked_sub(TAIL as u64)
        .and_then(|rel| base_offset.checked_add(rel))
        .ok_or("not an hd native artifact")?;
    file.seek(SeekFrom::Start(tail_offset))
        .map_err(|_| "not an hd native artifact")?;
    let mut tail = [0; TAIL];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let (rel_start, key, startup_len, cold_len) = parse_tail(&tail, len)?;
    let start = base_offset
        .checked_add(rel_start)
        .ok_or("native metadata offset overflows")?;
    Ok((start, key, startup_len, cold_len))
}

/// Borrowed slices of an in-memory `HDNATIV2` image (`code`, `startup`, `cold`).
#[derive(Clone, Copy, Debug)]
pub struct NativeParts<'a> {
    pub code: &'a [u8],
    pub startup: &'a [u8],
    pub cold: &'a [u8],
    pub key: Hash128,
}

/// Parses an in-memory `HDNATIV2` image using the canonical 40-byte tail reader.
///
/// cost: O(1) bounds validation, zero copies.
pub fn parse_bytes(bytes: &[u8]) -> Result<NativeParts<'_>, String> {
    if bytes.len() < TAIL {
        return Err("not an hd native artifact".into());
    }
    let tail: &[u8; TAIL] = bytes[bytes.len() - TAIL..]
        .try_into()
        .map_err(|_| "not an hd native artifact")?;
    let (rel_start, key, startup_len, cold_len) = parse_tail(tail, bytes.len() as u64)?;
    let code_end = usize::try_from(rel_start).map_err(|e| e.to_string())?;
    let startup_end = code_end
        .checked_add(usize::try_from(startup_len).map_err(|e| e.to_string())?)
        .ok_or("native metadata size overflows")?;
    let cold_end = startup_end
        .checked_add(usize::try_from(cold_len).map_err(|e| e.to_string())?)
        .ok_or("native metadata size overflows")?;
    Ok(NativeParts {
        code: &bytes[..code_end],
        startup: &bytes[code_end..startup_end],
        cold: &bytes[startup_end..cold_end],
        key,
    })
}

/// Adds the split Wasm metadata projection (startup sections, then cold
/// debug/position sections) and its build-input key.
pub fn encode(mut native: Vec<u8>, wasm: &[u8], key: Hash128) -> Result<Vec<u8>, String> {
    let (startup, cold) = crate::imports::metadata_projection_parts(wasm)?;
    native.extend_from_slice(&startup);
    native.extend_from_slice(&cold);
    native.extend_from_slice(&key.0.to_le_bytes());
    native.extend_from_slice(
        &u64::try_from(startup.len())
            .map_err(|e| e.to_string())?
            .to_le_bytes(),
    );
    native.extend_from_slice(
        &u64::try_from(cold.len())
            .map_err(|e| e.to_string())?
            .to_le_bytes(),
    );
    native.extend_from_slice(MAGIC);
    Ok(native)
}

/// A program image. Native images carry only the metadata needed by hd;
/// the execution engine maps their machine code from the open file.
#[derive(Clone, Copy)]
pub enum Image<'a> {
    Wasm(&'a [u8]),
    /// A module that hd itself linked for the engine that runs it: on hd's own
    /// engine its functions may be in hd's low-level IR.
    Linked(&'a [u8]),
    Native(&'a Native),
}

#[cfg(test)]
mod tests {
    use super::{Native, OLD_MAGICS, encode};
    use hd_base::Hash128;

    #[test]
    fn open_key_reads_tail_and_rejects_bad_artifacts() {
        let dir = std::env::temp_dir().join(format!("hd-artifact-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let wasm = b"\0asm\x01\0\0\0";
        let key = Hash128(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210);
        let bytes = encode(vec![1, 2, 3, 4], wasm, key).expect("encode");
        let ok_path = dir.join("ok.native");
        std::fs::write(&ok_path, &bytes).expect("write");
        assert_eq!(Native::open_key(&ok_path), Ok(key));

        for (i, magic) in OLD_MAGICS.iter().enumerate() {
            let mut old = bytes.clone();
            let len = old.len();
            old[len - 8..].copy_from_slice(magic);
            let old_path = dir.join(format!("old-{i}.native"));
            std::fs::write(&old_path, &old).expect("write");
            assert!(
                Native::open_key(&old_path)
                    .unwrap_err()
                    .contains("older hd")
            );
        }

        let short_path = dir.join("short.native");
        std::fs::write(&short_path, b"tiny").expect("write");
        assert!(Native::open_key(&short_path).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_skips_cold_sections_and_full_metadata_restores_them() {
        let dir = std::env::temp_dir().join(format!("hd-artifact-cold-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        let mut push_custom = |name: &str, payload: &[u8]| {
            let mut body = Vec::new();
            hd_base::leb::put(&mut body, name.len() as u64);
            body.extend_from_slice(name.as_bytes());
            body.extend_from_slice(payload);
            wasm.push(0);
            hd_base::leb::put(&mut wasm, body.len() as u64);
            wasm.extend_from_slice(&body);
        };
        push_custom("hd.positions", &vec![0xAB; 32_768]);
        push_custom("hd.build", b"\x01\x02");
        push_custom("hd.lines", &vec![0xCD; 16_384]);
        push_custom("name", &vec![0xEF; 4_096]);
        let key = Hash128(42);
        let bytes = encode(vec![1, 2, 3, 4], &wasm, key).expect("encode");
        let path = dir.join("cold.native");
        std::fs::write(&path, &bytes).expect("write");

        let native = Native::open(&path).expect("open");
        assert_eq!(native.key, key);
        assert!(
            native.metadata.len() < 128,
            "cold sections should stay on disk: {} B",
            native.metadata.len()
        );
        let startup = crate::sections_of(&native.metadata, &[], &["hd.build", "hd.positions"])
            .expect("startup sections");
        assert_eq!(startup.len(), 1);

        let full = native.full_metadata().expect("full metadata");
        assert_eq!(full.len(), wasm.len());
        let all = crate::sections_of(
            &full,
            &[],
            &["hd.build", "hd.positions", "hd.lines", "name"],
        )
        .expect("all sections");
        assert_eq!(all.len(), 4);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
