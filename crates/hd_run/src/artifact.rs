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

/// An open native image and the hd metadata that describes that same file.
/// Holding the file also lets a running installation survive replacement.
pub struct Native {
    file: File,
    pub metadata: Vec<u8>,
    pub key: Hash128,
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

    /// Reads a fixed tail and the metadata, never the native image.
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
        let (start, key, len) = read_tail(&mut file)?;
        let len = usize::try_from(len).map_err(|e| e.to_string())?;
        let mut metadata = Vec::new();
        metadata.try_reserve_exact(len).map_err(|e| e.to_string())?;
        metadata.resize(len, 0);
        file.seek(SeekFrom::Start(start))
            .and_then(|_| file.read_exact(&mut metadata))
            .map_err(|e| e.to_string())?;
        crate::module_imports(&metadata)?;
        crate::module_exports(&metadata)?;
        Ok(Self {
            file,
            metadata,
            key,
        })
    }

    /// A handle to the same image that supplied the metadata.
    pub fn file(&self) -> Result<File, String> {
        self.file.try_clone().map_err(|e| e.to_string())
    }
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
    /// A module that hd itself linked for the engine that runs it: on hd's own
    /// engine its functions may be in hd's low-level IR.
    Linked(&'a [u8]),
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
}
