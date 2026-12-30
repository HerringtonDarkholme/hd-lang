//! Native artifacts keep hd's metadata after the engine's native image.
//! The fixed tail locates the metadata without reading the native code.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use hd_base::Hash128;

/// The last bytes of an image: machine code of hd's own engine
/// (`crates/hd_engine`).
const MAGIC: &[u8; 8] = b"HDNATIV1";

/// The last bytes of an image that hd 0.0.16 or an older one made, whose
/// machine code no engine here runs.
const OLD_MAGIC: &[u8; 8] = b"HDCWASM1";

const TAIL: usize = 32;

/// Custom sections that are only needed on a panic trace or profile naming,
/// never during normal module loading or startup.
const COLD_SECTIONS: &[&str] = &[
    "hd.code.starts",
    "hd.lines",
    "hd.positions",
    "hd.names",
    "name",
];

/// An open native image and the hd startup metadata that describes that same
/// file. Cold debug/position sections (`hd.code.starts`, `hd.lines`,
/// `hd.positions`, `hd.names`, `name`) stay on disk until [`Native::full_metadata`]
/// is requested (on a panic trace or profile).
/// Holding the file also lets a running installation survive replacement.
pub struct Native {
    file: File,
    pub metadata: Vec<u8>,
    pub key: Hash128,
    meta_start: u64,
    meta_len: u64,
}

impl Native {
    /// Reads only the 32-byte fixed tail and validates the magic and metadata
    /// bounds, returning the artifact key without reading or parsing metadata.
    ///
    /// cost: one open, one seek, one 32-byte read, zero heap allocations.
    pub fn open_key(path: &Path) -> Result<Hash128, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let (_, key, _) = read_tail(&mut file)?;
        Ok(key)
    }

    /// Reads the fixed tail and startup metadata sections, skipping cold
    /// panic-position and symbol sections on disk without allocating or
    /// faulting them into memory.
    ///
    /// cost: O(startup metadata bytes + number of sections); cold debug
    /// sections are skipped via seek.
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
        let mut file = options.open(path).map_err(|e| e.to_string())?;
        let (meta_start, key, meta_len) = read_tail(&mut file)?;
        let metadata = read_startup_metadata(&mut file, meta_start, meta_len)?;
        crate::module_imports(&metadata)?;
        crate::module_exports(&metadata)?;
        Ok(Self {
            file,
            metadata,
            key,
            meta_start,
            meta_len,
        })
    }

    /// Reads the complete metadata projection from the underlying file,
    /// including cold panic-position and symbol sections (`hd.code.starts`,
    /// `hd.lines`, `hd.positions`, `hd.names`, `name`).
    pub fn full_metadata(&self) -> Result<Vec<u8>, String> {
        let mut file = self.file.try_clone().map_err(|e| e.to_string())?;
        let len = usize::try_from(self.meta_len).map_err(|e| e.to_string())?;
        let mut full = Vec::new();
        full.try_reserve_exact(len).map_err(|e| e.to_string())?;
        full.resize(len, 0);
        file.seek(SeekFrom::Start(self.meta_start))
            .and_then(|_| file.read_exact(&mut full))
            .map_err(|e| e.to_string())?;
        Ok(full)
    }

    /// A handle to the same image that supplied the metadata.
    pub fn file(&self) -> Result<File, String> {
        self.file.try_clone().map_err(|e| e.to_string())
    }
}

/// Bounded buffered reader over `[base .. base + len)` of a file, using a
/// small stack buffer so reading small startup metadata sections takes a
/// single `read` syscall and skipping large cold sections uses `seek` without
/// faulting their bytes into memory.
struct BoundedReader<'a> {
    file: &'a mut File,
    base: u64,
    len: u64,
    /// Logical byte offset within `[0..len)`.
    pos: u64,
    buf: [u8; 8192],
    /// Logical offset of `buf[0]`.
    buf_at: u64,
    /// Valid bytes in `buf[..buf_len]`.
    buf_len: usize,
}

impl<'a> BoundedReader<'a> {
    fn new(file: &'a mut File, base: u64, len: u64) -> Result<Self, String> {
        file.seek(SeekFrom::Start(base))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            file,
            base,
            len,
            pos: 0,
            buf: [0; 8192],
            buf_at: 0,
            buf_len: 0,
        })
    }

    fn remaining(&self) -> u64 {
        self.len - self.pos
    }

    fn fill(&mut self) -> Result<usize, String> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let max_read = usize::try_from(self.len - self.pos)
            .unwrap_or(self.buf.len())
            .min(self.buf.len());
        self.buf_at = self.pos;
        let mut got = 0;
        while got == 0 {
            let n = self
                .file
                .read(&mut self.buf[..max_read])
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("the module ends early".into());
            }
            got = n;
        }
        self.buf_len = got;
        Ok(got)
    }

    fn byte(&mut self) -> Result<u8, String> {
        if self.pos >= self.len {
            return Err("the module ends early".into());
        }
        if self.pos < self.buf_at || self.pos >= self.buf_at + self.buf_len as u64 {
            self.fill()?;
        }
        let idx = usize::try_from(self.pos - self.buf_at).map_err(|e| e.to_string())?;
        let b = self.buf[idx];
        self.pos += 1;
        Ok(b)
    }

    fn leb(&mut self) -> Result<u64, String> {
        let mut val: u64 = 0;
        let mut shift: u32 = 0;
        for _ in 0..10 {
            let b = self.byte()?;
            if shift == 63 && b > 1 {
                return Err("a number is too long".into());
            }
            val |= u64::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                return Ok(val);
            }
            shift += 7;
        }
        Err("a number is too long".into())
    }

    fn read_into(&mut self, out: &mut Vec<u8>, count: usize) -> Result<(), String> {
        if (count as u64) > self.remaining() {
            return Err("the module ends early".into());
        }
        out.try_reserve(count).map_err(|e| e.to_string())?;
        let mut left = count;
        while left > 0 {
            if self.pos >= self.buf_at && self.pos < self.buf_at + self.buf_len as u64 {
                let start = usize::try_from(self.pos - self.buf_at).map_err(|e| e.to_string())?;
                let avail = (self.buf_len - start).min(left);
                out.extend_from_slice(&self.buf[start..start + avail]);
                self.pos += avail as u64;
                left -= avail;
            } else if left >= self.buf.len() {
                let old_len = out.len();
                out.resize(old_len + left, 0);
                self.file
                    .read_exact(&mut out[old_len..])
                    .map_err(|e| e.to_string())?;
                self.pos += left as u64;
                self.buf_len = 0;
                left = 0;
            } else {
                self.fill()?;
            }
        }
        Ok(())
    }

    fn skip(&mut self, count: u64) -> Result<(), String> {
        if count > self.remaining() {
            return Err("the module ends early".into());
        }
        let target = self.pos + count;
        if target >= self.buf_at && target <= self.buf_at + self.buf_len as u64 {
            self.pos = target;
            return Ok(());
        }
        self.file
            .seek(SeekFrom::Start(self.base + target))
            .map_err(|e| e.to_string())?;
        self.pos = target;
        self.buf_len = 0;
        Ok(())
    }
}

/// Reads the Wasm metadata projection, copying startup sections (`import`,
/// `export`, `hd.build`, `hd.capabilities`, `hd.c.tables`, `hd.cycles`, etc.)
/// into memory while skipping cold debug/position sections on disk.
fn read_startup_metadata(file: &mut File, start: u64, len: u64) -> Result<Vec<u8>, String> {
    let mut r = BoundedReader::new(file, start, len)?;
    let mut magic = Vec::with_capacity(8);
    if len < 8 {
        return Err("not a Wasm module".into());
    }
    r.read_into(&mut magic, 8)?;
    if magic != b"\0asm\x01\0\0\0" {
        return Err("not a Wasm module".into());
    }
    let mut out = magic;
    while r.remaining() > 0 {
        let id = r.byte()?;
        let size = r.leb()?;
        if size > r.remaining() {
            return Err("a section is too long".into());
        }
        if id == 0 {
            let body_start = r.pos;
            let name_len = r.leb()?;
            let name_consumed = r.pos - body_start;
            let body_after_name = size
                .checked_sub(name_consumed)
                .and_then(|rem| rem.checked_sub(name_len))
                .ok_or("the module ends early")?;
            if name_len <= 32 {
                let nlen = usize::try_from(name_len).map_err(|e| e.to_string())?;
                let mut name_buf = Vec::with_capacity(nlen);
                r.read_into(&mut name_buf, nlen)?;
                let cold =
                    std::str::from_utf8(&name_buf).is_ok_and(|name| COLD_SECTIONS.contains(&name));
                if cold {
                    r.skip(body_after_name)?;
                } else {
                    out.push(0);
                    hd_base::leb::put(&mut out, size);
                    hd_base::leb::put(&mut out, name_len);
                    out.extend_from_slice(&name_buf);
                    let rest = usize::try_from(body_after_name).map_err(|e| e.to_string())?;
                    r.read_into(&mut out, rest)?;
                }
            } else {
                out.push(0);
                hd_base::leb::put(&mut out, size);
                hd_base::leb::put(&mut out, name_len);
                let total =
                    usize::try_from(name_len + body_after_name).map_err(|e| e.to_string())?;
                r.read_into(&mut out, total)?;
            }
        } else {
            out.push(id);
            hd_base::leb::put(&mut out, size);
            let count = usize::try_from(size).map_err(|e| e.to_string())?;
            r.read_into(&mut out, count)?;
        }
    }
    Ok(out)
}

fn read_tail(file: &mut File) -> Result<(u64, Hash128, u64), String> {
    let end = file
        .seek(SeekFrom::End(-32))
        .map_err(|_| "not an hd native artifact")?;
    let mut tail = [0; TAIL];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    if tail[24..] == *OLD_MAGIC {
        return Err("an older hd made this native artifact".into());
    }
    if tail[24..] != *MAGIC {
        return Err("not an hd native artifact".into());
    }
    let key = Hash128(u128::from_le_bytes(
        tail[..16].try_into().map_err(|_| "invalid native key")?,
    ));
    let len = u64::from_le_bytes(
        tail[16..24]
            .try_into()
            .map_err(|_| "invalid native metadata size")?,
    );
    let start = end
        .checked_sub(len)
        .ok_or("native metadata extends before the image")?;
    if start == 0 {
        return Err("native artifact has no code image".into());
    }
    Ok((start, key, len))
}

/// Adds the existing Wasm metadata projection and its build-input key.
pub fn encode(mut native: Vec<u8>, wasm: &[u8], key: Hash128) -> Result<Vec<u8>, String> {
    let metadata = crate::metadata_projection(wasm)?;
    native.extend_from_slice(&metadata);
    native.extend_from_slice(&key.0.to_le_bytes());
    native.extend_from_slice(
        &u64::try_from(metadata.len())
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
    Native(&'a Native),
}

#[cfg(test)]
mod tests {
    use super::{Native, OLD_MAGIC, encode};
    use hd_base::Hash128;

    #[test]
    fn open_key_reads_tail_and_rejects_bad_artifacts() {
        let dir = std::env::temp_dir().join(format!("hd-artifact-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let wasm = b"\0asm\x01\0\0\0";
        let key = Hash128(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210);
        let bytes = encode(vec![1, 2, 3, 4], wasm, key).expect("encode");
        let ok_path = dir.join("ok.cwasm");
        std::fs::write(&ok_path, &bytes).expect("write");
        assert_eq!(Native::open_key(&ok_path), Ok(key));

        let mut old = bytes.clone();
        let len = old.len();
        old[len - 8..].copy_from_slice(OLD_MAGIC);
        let old_path = dir.join("old.cwasm");
        std::fs::write(&old_path, &old).expect("write");
        assert!(
            Native::open_key(&old_path)
                .unwrap_err()
                .contains("older hd")
        );

        let short_path = dir.join("short.cwasm");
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
        push_custom("hd.build", b"\x01\x02");
        push_custom("hd.positions", &vec![0xAB; 32_768]);
        push_custom("hd.lines", &vec![0xCD; 16_384]);
        push_custom("name", &vec![0xEF; 4_096]);
        let key = Hash128(42);
        let bytes = encode(vec![1, 2, 3, 4], &wasm, key).expect("encode");
        let path = dir.join("cold.cwasm");
        std::fs::write(&path, &bytes).expect("write");

        let native = Native::open(&path).expect("open");
        assert_eq!(native.key, key);
        assert!(
            native.metadata.len() < 128,
            "cold sections should be skipped: {} B",
            native.metadata.len()
        );
        let startup = crate::sections_of(&native.metadata, &[], &["hd.build", "hd.positions"])
            .expect("startup sections");
        assert_eq!(startup.len(), 1);

        let full = native.full_metadata().expect("full metadata");
        assert_eq!(full, wasm);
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
