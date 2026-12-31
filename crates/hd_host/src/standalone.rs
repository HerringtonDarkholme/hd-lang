//! Standalone executable packaging and loading (`lane/standalone-exe`).
//!
//! Prior art:
//! - `deno compile` (`denort` + `libsui`): prebuilt runtime binary with the
//!   application payload injected into a native Mach-O segment (`__HD`) before
//!   `__LINKEDIT` (and appended on ELF/PE).
//! - Go `cmd/internal/codesign`: pure in-process Mach-O ad-hoc
//!   `LC_CODE_SIGNATURE` (`CS_ADHOC | CS_LINKER_SIGNED`, SHA-256 per 4 KiB
//!   page) requiring no C compiler, linker, or external `codesign` tool.
//!
//! Layout inside the container (ELF EOF overlay, PE EOF overlay, or Mach-O
//! `__HD` segment):
//!
//! ```text
//! [native image bytes (HDNATIV2), page-aligned start][config wire][48B trailer]
//! ```
//!
//! Trailer (48 bytes, little-endian):
//! - `payload_offset: u64` — absolute file offset of the embedded native image
//! - `native_len: u64` — length of the embedded native image (including 40B `HDNATIV2` tail)
//! - `config_len: u64` — length of the encoded [`StandaloneConfig`]
//! - `payload_hash: u128` — xxh3-128 of `native || config`
//! - `magic: [u8; 8]` — `b"HDEXEC01"`
//!
//! Startup cost: one `open(current_exe)`, one 48-byte read (plus one 4 KiB
//! header read on Mach-O to locate `__HD`), one `config` read, and one
//! zero-copy `mmap` of the `.native` image. No whole-file hash is computed at
//! startup; cut or corrupted files are refused by checked bounds, trailer magic,
//! `HDNATIV2` magic, `hdengin8` magic, and `Engine::compatibility`.

#![allow(
    clippy::cast_possible_truncation,
    reason = "standalone packaging targets 64-bit hosts and validates 4 GiB Mach-O bounds before casting"
)]

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use hd_base::wire::{Reader, Writer};
use hd_run::{Consent, Grants, Instance as _, Limit, artifact::Native};

/// Trailer magic identifying a standalone `hd` executable (version 1).
const MAGIC: &[u8; 8] = b"HDEXEC01";

/// Fixed trailer length: `payload_offset(8) + native_len(8) + config_len(8) + hash(16) + magic(8)`.
const TRAILER_LEN: usize = 48;

/// Alignment for ELF and PE payloads: 64 KiB covers both 4 KiB and 64 KiB
/// Linux arm64 kernels as well as Windows `MapViewOfFile` allocation granularity.
const ELF_PE_ALIGN: u64 = 65_536;

/// Alignment for Mach-O 64-bit segments (arm64 macOS 16 KiB pages).
const MACHO_ALIGN: u64 = 16_384;

/// Config wire format version.
const CONFIG_VERSION: u8 = 1;

/// Build-time runtime configuration embedded beside the program's `.native` image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StandaloneConfig {
    /// Program name reported by `Args.program`.
    pub program: String,
    /// Resolved capability grants (`limits` and manifest `consent`).
    pub grants: Grants,
    /// Optional wall-clock limit in milliseconds.
    pub wall_ms: Option<u64>,
    /// Optional precompiled panic line-table stage image (`frames.native`)
    /// mapped lazily only when the program panics.
    pub frames_image: Option<Vec<u8>>,
}

impl StandaloneConfig {
    /// Encodes this configuration into `hd_base::wire` bytes.
    ///
    /// cost: linear in grant entries and optional frames image bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u8(CONFIG_VERSION);
        w.str(&self.program);
        let limits: Vec<(&str, &Limit)> = self.grants.limits().collect();
        w.len_of(&limits);
        for (key, limit) in limits {
            w.str(key);
            match limit {
                Limit::Deny => w.u8(0),
                Limit::Entries(entries) => {
                    w.u8(1);
                    w.len_of(entries);
                    for entry in entries {
                        w.str(entry);
                    }
                }
            }
        }
        let consent: Vec<(&str, bool)> = self.grants.consent.entries().collect();
        w.len_of(&consent);
        for (key, ok) in consent {
            w.str(key);
            w.u8(u8::from(ok));
        }
        match self.wall_ms {
            Some(ms) => {
                w.u8(1);
                w.u64(ms);
            }
            None => w.u8(0),
        }
        match &self.frames_image {
            Some(bytes) => {
                w.u8(1);
                w.blob(bytes);
            }
            None => w.u8(0),
        }
        w.bytes
    }

    /// Decodes a configuration from `hd_base::wire` bytes.
    ///
    /// cost: linear in encoded bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Reader::new(bytes);
        let version = r.u8();
        if version != CONFIG_VERSION {
            return Err(format!(
                "unsupported standalone executable config version {version}"
            ));
        }
        let program = r.str().to_owned();
        let limit_count = r.count();
        let mut limits = Vec::with_capacity(limit_count.min(1024));
        for _ in 0..limit_count {
            let key = r.str().to_owned();
            let kind = r.u8();
            let limit = match kind {
                0 => Limit::Deny,
                1 => {
                    let n = r.count();
                    let mut entries = Vec::with_capacity(n.min(1024));
                    for _ in 0..n {
                        entries.push(r.str().to_owned());
                    }
                    Limit::Entries(entries)
                }
                _ => return Err("malformed standalone grant entry".into()),
            };
            limits.push((key, limit));
        }
        let consent_count = r.count();
        let mut consent_entries = Vec::with_capacity(consent_count.min(1024));
        for _ in 0..consent_count {
            let key = r.str().to_owned();
            let ok = r.u8();
            if ok > 1 {
                return Err("malformed standalone consent entry".into());
            }
            consent_entries.push((key, ok != 0));
        }
        let has_wall = r.u8();
        let wall_ms = match has_wall {
            0 => None,
            1 => Some(r.u64()),
            _ => return Err("malformed standalone wall limit".into()),
        };
        let has_frames = r.u8();
        let frames_image = match has_frames {
            0 => None,
            1 => Some(r.blob().to_vec()),
            _ => return Err("malformed standalone frames image".into()),
        };
        if !r.ok() || !r.at_end() {
            return Err("truncated or trailing standalone executable config".into());
        }
        let mut grants = Grants::with_limits(limits);
        grants.consent = Consent::from_iter(consent_entries);
        Ok(Self {
            program,
            grants,
            wall_ms,
            frames_image,
        })
    }
}

/// An opened standalone executable payload ready to run.
pub struct Embedded {
    pub native: Native,
    pub config: StandaloneConfig,
}

/// Why [`open_embedded`] did not find a runnable embedded payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The executable is a bare `hd-runtime` stub with no embedded payload
    /// (missing Mach-O `__HD` segment or ELF/PE `HDEXEC01` trailer).
    NotPackaged(String),
    /// The executable has a standalone payload marker or is truncated/damaged.
    Corrupted(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPackaged(why) | Self::Corrupted(why) => f.write_str(why),
        }
    }
}

/// Parsed 48-byte trailer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trailer {
    payload_offset: u64,
    native_len: u64,
    config_len: u64,
    payload_hash: u128,
}

impl Trailer {
    fn encode(&self) -> [u8; TRAILER_LEN] {
        let mut out = [0u8; TRAILER_LEN];
        out[0..8].copy_from_slice(&self.payload_offset.to_le_bytes());
        out[8..16].copy_from_slice(&self.native_len.to_le_bytes());
        out[16..24].copy_from_slice(&self.config_len.to_le_bytes());
        out[24..40].copy_from_slice(&self.payload_hash.to_le_bytes());
        out[40..48].copy_from_slice(MAGIC);
        out
    }

    fn decode(bytes: &[u8; TRAILER_LEN]) -> Result<Self, String> {
        if &bytes[40..48] != MAGIC {
            return Err("not a standalone hd executable (missing trailer magic)".into());
        }
        let payload_offset = u64::from_le_bytes(bytes[0..8].try_into().expect("8 bytes"));
        let native_len = u64::from_le_bytes(bytes[8..16].try_into().expect("8 bytes"));
        let config_len = u64::from_le_bytes(bytes[16..24].try_into().expect("8 bytes"));
        let payload_hash = u128::from_le_bytes(bytes[24..40].try_into().expect("16 bytes"));
        Ok(Self {
            payload_offset,
            native_len,
            config_len,
            payload_hash,
        })
    }
}

/// Opens the embedded native image and configuration from `exe_path`.
///
/// Supports ELF, PE (EOF trailer), and 64-bit Mach-O (`__HD` segment).
/// Refuses cut or corrupted files via checked bounds and magic checks before
/// any code is mapped.
///
/// cost: O(1) header/trailer reads + `config_len` + startup metadata read;
/// never hashes or scans the full executable at startup.
pub fn open_embedded(exe_path: &Path) -> Result<Embedded, OpenError> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
        options.access_mode(FILE_GENERIC_READ | FILE_GENERIC_EXECUTE);
    }
    let mut file = options
        .open(exe_path)
        .map_err(|e| OpenError::Corrupted(format!("{}: {e}", exe_path.display())))?;
    let file_len = file
        .metadata()
        .map_err(|e| OpenError::Corrupted(format!("{}: {e}", exe_path.display())))?
        .len();
    if file_len < TRAILER_LEN as u64 {
        return Err(OpenError::Corrupted(
            "standalone executable is truncated".into(),
        ));
    }

    // Detect container format from the first 4 bytes.
    let mut magic4 = [0u8; 4];
    file.read_exact(&mut magic4)
        .map_err(|e| OpenError::Corrupted(format!("cannot read executable header: {e}")))?;

    let is_macho = u32::from_le_bytes(magic4) == macho::MH_MAGIC_64;
    let (region_start, region_end, required_align) = if is_macho {
        let (seg_off, seg_size) = macho::find_hd_segment(&mut file, file_len)?;
        let seg_end = seg_off
            .checked_add(seg_size)
            .filter(|&end| end <= file_len)
            .ok_or_else(|| {
                OpenError::Corrupted("Mach-O __HD segment extends past end of file".into())
            })?;
        (seg_off, seg_end, MACHO_ALIGN)
    } else {
        (0u64, file_len, 4096u64)
    };

    let trailer_pos = region_end
        .checked_sub(TRAILER_LEN as u64)
        .filter(|&pos| pos >= region_start)
        .ok_or_else(|| OpenError::Corrupted("standalone executable payload is truncated".into()))?;
    file.seek(SeekFrom::Start(trailer_pos))
        .map_err(|e| OpenError::Corrupted(format!("cannot seek to standalone trailer: {e}")))?;
    let mut raw_trailer = [0u8; TRAILER_LEN];
    file.read_exact(&mut raw_trailer)
        .map_err(|e| OpenError::Corrupted(format!("cannot read standalone trailer: {e}")))?;
    let trailer = Trailer::decode(&raw_trailer).map_err(|why| {
        if is_macho {
            // Mach-O already has a `__HD` segment, so a missing trailer means corruption.
            OpenError::Corrupted(why)
        } else {
            OpenError::NotPackaged(why)
        }
    })?;

    // Validate checked bounds so a cut or malformed file is refused before mapping.
    if trailer.payload_offset < region_start
        || !trailer.payload_offset.is_multiple_of(required_align)
    {
        return Err(OpenError::Corrupted(
            "standalone executable payload offset is invalid or unaligned".into(),
        ));
    }
    let config_start = trailer
        .payload_offset
        .checked_add(trailer.native_len)
        .ok_or_else(|| {
            OpenError::Corrupted("standalone executable native length overflows".into())
        })?;
    let payload_end = config_start
        .checked_add(trailer.config_len)
        .ok_or_else(|| {
            OpenError::Corrupted("standalone executable config length overflows".into())
        })?;
    if trailer.native_len == 0 || payload_end > trailer_pos {
        return Err(OpenError::Corrupted(
            "standalone executable payload is truncated or out of bounds".into(),
        ));
    }

    let config_len = usize::try_from(trailer.config_len)
        .map_err(|_| OpenError::Corrupted("standalone config too large".into()))?;
    let mut config_bytes = Vec::new();
    config_bytes
        .try_reserve_exact(config_len)
        .map_err(|e| OpenError::Corrupted(format!("cannot allocate config buffer: {e}")))?;
    config_bytes.resize(config_len, 0);
    file.seek(SeekFrom::Start(config_start))
        .map_err(|e| OpenError::Corrupted(format!("cannot seek to standalone config: {e}")))?;
    file.read_exact(&mut config_bytes)
        .map_err(|e| OpenError::Corrupted(format!("cannot read standalone config: {e}")))?;
    let config = StandaloneConfig::decode(&config_bytes).map_err(OpenError::Corrupted)?;

    let native = Native::open_range(file, trailer.payload_offset, trailer.native_len)
        .map_err(OpenError::Corrupted)?;
    Ok(Embedded { native, config })
}

/// Packages a prebuilt `hd-runtime` stub with a compiled `.native` image and
/// [`StandaloneConfig`] into a single standalone executable.
///
/// - On ELF (`\x7fELF`) and PE (`MZ`): pads the stub to 64 KiB and appends
///   `[native][config][48B trailer]`.
/// - On 64-bit Mach-O (`0xFEEDFACF`): strips any existing `LC_CODE_SIGNATURE`,
///   injects a 16 KiB-aligned `__HD` segment before `__LINKEDIT`, shifts
///   `__LINKEDIT` and all linkedit load-command offsets, and writes a fresh
///   ad-hoc `LC_CODE_SIGNATURE` (SHA-256 per 4 KiB page) so Apple Silicon
///   starts the binary and `codesign --verify --strict` passes.
///
/// cost: O(stub + native + config) bytes, single linear pass (plus one SHA-256
/// pass over the output on Mach-O for ad-hoc code signing).
pub fn package(
    runtime_stub: &[u8],
    native_image: &[u8],
    config: &StandaloneConfig,
) -> Result<Vec<u8>, String> {
    if runtime_stub.len() < 4 {
        return Err("runtime stub is too small to be an executable".into());
    }
    if native_image.len() < 40 {
        return Err("native image is too small".into());
    }
    let config_bytes = config.encode();
    let payload_hash = {
        let mut h = hd_base::StableHasher::new("hd-standalone-v1");
        h.bytes(native_image);
        h.bytes(&config_bytes);
        h.finish().0
    };

    let magic4 = u32::from_le_bytes(runtime_stub[0..4].try_into().expect("4 bytes"));
    if magic4 == macho::MH_MAGIC_64 {
        macho::inject_and_sign(
            runtime_stub,
            native_image,
            &config_bytes,
            payload_hash,
            &config.program,
        )
    } else if runtime_stub.starts_with(b"\x7fELF") || runtime_stub.starts_with(b"MZ") {
        let payload_offset = (runtime_stub.len() as u64)
            .checked_next_multiple_of(ELF_PE_ALIGN)
            .ok_or("executable size overflows")?;
        let trailer = Trailer {
            payload_offset,
            native_len: native_image.len() as u64,
            config_len: config_bytes.len() as u64,
            payload_hash,
        };
        let total = usize::try_from(payload_offset)
            .map_err(|_| "executable size overflows")?
            .checked_add(native_image.len())
            .and_then(|n| n.checked_add(config_bytes.len()))
            .and_then(|n| n.checked_add(TRAILER_LEN))
            .ok_or("executable size overflows")?;
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(runtime_stub);
        out.resize(payload_offset as usize, 0);
        out.extend_from_slice(native_image);
        out.extend_from_slice(&config_bytes);
        out.extend_from_slice(&trailer.encode());
        Ok(out)
    } else {
        Err("unsupported runtime stub binary format (expected ELF, PE, or 64-bit Mach-O)".into())
    }
}

/// Locates the prebuilt `hd-runtime` stub binary beside `exe_dir` or via `HD_RUNTIME`.
#[must_use]
pub fn find_runtime_stub(exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(env_path) = std::env::var_os("HD_RUNTIME").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(env_path);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) {
        "hd-runtime.exe"
    } else {
        "hd-runtime"
    };
    if let Some(dir) = exe_dir {
        for candidate in [dir.join("lib").join(name), dir.join(name)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Symbolizes `frames` from `full_metadata` by lazily loading and running the
/// embedded `frames_stage.native` image (the single `selfhost/src/diag/{line_table,trace}.hd`
/// implementation — no duplicate Rust line-table decoder).
///
/// Called only after a guest panic; normal runs pay zero cost.
///
/// # Safety
/// `frames_image` must be a valid `.native` image produced by a compatible
/// `hd_engine` build (embedded at package time by `hd`).
#[allow(unsafe_code)]
pub unsafe fn format_panic_frames(
    frames_image: &[u8],
    full_metadata: &[u8],
    frames: &[hd_run::RawFrame],
) -> Result<String, String> {
    #[derive(Clone, Copy)]
    enum Op {
        Ask,
        Answer,
        Bytes,
    }
    struct FramesProvider {
        ops: Vec<Op>,
        job: Vec<u8>,
        out: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    }
    fn dispatch(
        provider: &mut dyn std::any::Any,
        method: usize,
        args: &[u8],
        borrowed: &mut crate::native::Borrowed<'_>,
        _: &mut crate::native::Handles,
    ) -> crate::native::Dispatched {
        let p = crate::native::wire::provider::<FramesProvider>(provider)?;
        let Some(&op) = p.ops.get(method) else {
            return Err(crate::native::wire::unknown_method(method).into());
        };
        let d = &mut crate::native::wire::Decoder::new(args);
        let mut reply = Vec::new();
        match op {
            Op::Ask => {
                let _req = borrowed
                    .slice::<u8>(0)
                    .map_err(crate::native::Failure::Threw)?;
                let mut handles = crate::native::Handles::default();
                let mut e = crate::native::wire::Encoder::new(&mut handles);
                e.unsigned(p.job.len() as u64);
                reply = e.into_bytes();
            }
            Op::Answer => {
                let into = borrowed
                    .slice_mut::<u8>(0)
                    .map_err(crate::native::Failure::Threw)?;
                if into.len() != p.job.len() {
                    return Err(crate::native::Failure::Threw(crate::native::HostError(
                        "frames stage answer buffer length mismatch".into(),
                    )));
                }
                into.copy_from_slice(&p.job);
            }
            Op::Bytes => {
                let _tag: u32 = d.unsigned().map_err(crate::native::Failure::Threw)?;
                let col = borrowed
                    .slice::<u8>(0)
                    .map_err(crate::native::Failure::Threw)?;
                p.out
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .extend_from_slice(col);
            }
        }
        d.finish().map_err(crate::native::Failure::Threw)?;
        Ok(crate::native::Answer::Ready(reply))
    }

    if frames.is_empty() {
        return Ok(String::new());
    }
    let sections = hd_run::line_sections(full_metadata, &["hd.lines", "hd.positions"])?;
    let mut job = Writer::default();
    job.len_of(&sections);
    for (id, body) in &sections {
        job.u8(*id);
        job.blob(body);
    }
    job.len_of(frames);
    for (func, off) in frames {
        job.u32(*func);
        job.u32(*off);
    }

    // Parse the HDNATIV2 tail of `frames_image` in memory to extract its
    // startup metadata (containing the `pkg.host.Compiler` contract) and its
    // raw `hdengin8` machine code prefix.
    if frames_image.len() < 40 || &frames_image[frames_image.len() - 8..] != b"HDNATIV2" {
        return Err("embedded frames stage is not a valid HDNATIV2 image".into());
    }
    let tail = &frames_image[frames_image.len() - 40..];
    let startup_len = u64::from_le_bytes(tail[16..24].try_into().expect("8 bytes")) as usize;
    let cold_len = u64::from_le_bytes(tail[24..32].try_into().expect("8 bytes")) as usize;
    let meta_total = startup_len
        .checked_add(cold_len)
        .and_then(|n| n.checked_add(40))
        .ok_or("frames stage metadata size overflows")?;
    let meta_start = frames_image
        .len()
        .checked_sub(meta_total)
        .filter(|&s| s > 0)
        .ok_or("frames stage image is truncated")?;
    let startup_meta = &frames_image[meta_start..meta_start + startup_len];
    let code_bytes = &frames_image[..meta_start];

    let contract = hd_host_abi::schema::from_wasm(startup_meta)?
        .ok_or("frames stage declares no host contract")?;
    let root = contract
        .interfaces
        .iter()
        .find(|i| !i.handle)
        .ok_or("frames stage has no root host trait")?;

    let mut ops = Vec::with_capacity(root.methods.len());
    for m in &root.methods {
        ops.push(match m.member.as_str() {
            "ask" => Op::Ask,
            "answer" => Op::Answer,
            "bytes" => Op::Bytes,
            other => return Err(format!("frames stage has unexpected method `{other}`")),
        });
    }

    let config = crate::EngineConfig {
        epochs: false,
        profiler: None,
        ..crate::EngineConfig::default()
    };
    let engine = crate::NativeEngine::new(config)?;
    // SAFETY: caller guarantees `frames_image` is a compatible precompiled stage image.
    let raw_module = unsafe { hd_engine::Module::deserialize(&engine.engine, code_bytes) }
        .map_err(|e| format!("cannot load frames stage: {e:#}"))?;
    let package = engine
        .package_for(startup_meta, &raw_module)
        .map_err(|e| format!("cannot bind frames stage: {e:?}"))?;
    let module = crate::Module(std::sync::Arc::new(raw_module), None, package);

    let consent = root.selectors.iter().map(|s| (s.clone(), true)).collect();
    let setup = hd_run::HostSetup {
        grants: Grants::with_consent(consent),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: "frames".into(),
    };
    let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    // Only reached on panic (process is about to exit), so leaking the small
    // contract metadata slices once per process is bounded and avoids lifetime
    // plumbing into `Bindings::new`.
    let encoded: &'static [u8] = Box::leak(contract.encode().into_boxed_slice());
    let identity: &'static str = Box::leak(root.identity.to_string().into_boxed_str());
    let module_name: &'static str = Box::leak(root.module.clone().into_boxed_str());
    let mut bindings = crate::native::Bindings::new(encoded);
    bindings.register_dispatch(
        identity,
        module_name,
        Box::new(FramesProvider {
            ops,
            job: job.bytes,
            out: std::sync::Arc::clone(&out),
        }),
        dispatch,
    );
    let io = crate::HostIo {
        out: Box::new(std::io::sink()),
        err: Box::new(std::io::sink()),
        input: None,
    };
    let mut inst = engine
        .instantiate_with_bindings(&module, &setup, io, bindings)
        .map_err(|e| format!("cannot start frames stage: {e:?}"))?;
    let ended = match inst.init() {
        hd_run::RunEnd::Exit(0) => hd_run::drive(&mut inst, usize::MAX),
        other => other,
    };
    if !matches!(ended, hd_run::RunEnd::Exit(0)) {
        return Err(format!("frames stage failed: {ended:?}"));
    }
    let bytes = std::mem::take(
        &mut *out
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// 64-bit Mach-O segment injection + Go-style ad-hoc LC_CODE_SIGNATURE signer
// ---------------------------------------------------------------------------

mod macho {
    use std::fs::File;
    use std::io::{Read as _, Seek as _, SeekFrom};

    use super::{MACHO_ALIGN, TRAILER_LEN, Trailer};

    pub(super) const MH_MAGIC_64: u32 = 0xFEED_FACF;
    const HEADER_SIZE: usize = 32;
    const SEG64_SIZE: usize = 72;
    const SECT64_SIZE: usize = 80;
    const LINKEDIT_DATA_CMD_SIZE: usize = 16;

    const LC_SYMTAB: u32 = 0x02;
    const LC_DYSYMTAB: u32 = 0x0B;
    const LC_SEGMENT_64: u32 = 0x19;
    const LC_CODE_SIGNATURE: u32 = 0x1D;
    const LC_SEGMENT_SPLIT_INFO: u32 = 0x1E;
    const LC_DYLD_INFO: u32 = 0x22;
    const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
    const LC_FUNCTION_STARTS: u32 = 0x26;
    const LC_DATA_IN_CODE: u32 = 0x29;
    const LC_DYLIB_CODE_SIGN_DRS: u32 = 0x2B;
    const LC_LINKER_OPTIMIZATION_HINT: u32 = 0x2E;
    const LC_DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
    const LC_DYLD_CHAINED_FIXUPS: u32 = 0x8000_0034;

    const VM_PROT_READ: u32 = 1;
    const VM_PROT_EXECUTE: u32 = 4;

    const HD_SEGNAME: [u8; 16] = *b"__HD\0\0\0\0\0\0\0\0\0\0\0\0";
    const LINKEDIT_SEGNAME: &[u8] = b"__LINKEDIT";
    const TEXT_SEGNAME: &[u8] = b"__TEXT";

    fn u32_le(b: &[u8], off: usize) -> Result<u32, String> {
        let s: [u8; 4] = b
            .get(off..off + 4)
            .ok_or("truncated Mach-O")?
            .try_into()
            .map_err(|_| "truncated Mach-O")?;
        Ok(u32::from_le_bytes(s))
    }

    fn u64_le(b: &[u8], off: usize) -> Result<u64, String> {
        let s: [u8; 8] = b
            .get(off..off + 8)
            .ok_or("truncated Mach-O")?
            .try_into()
            .map_err(|_| "truncated Mach-O")?;
        Ok(u64::from_le_bytes(s))
    }

    fn put_u32_le(b: &mut [u8], off: usize, v: u32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn put_u64_le(b: &mut [u8], off: usize, v: u64) {
        b[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn seg_name(cmd: &[u8]) -> &[u8] {
        let raw = &cmd[8..24];
        let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        &raw[..end]
    }

    /// Reads the Mach-O header and load commands from `file` to locate the
    /// `__HD` segment's `(fileoff, filesize)`.
    ///
    /// cost: one read of `32 + sizeofcmds` bytes (typically < 4 KiB).
    pub(super) fn find_hd_segment(
        file: &mut File,
        file_len: u64,
    ) -> Result<(u64, u64), super::OpenError> {
        use super::OpenError;
        file.seek(SeekFrom::Start(0))
            .map_err(|e| OpenError::Corrupted(format!("cannot seek Mach-O header: {e}")))?;
        let mut hdr = [0u8; HEADER_SIZE];
        file.read_exact(&mut hdr)
            .map_err(|e| OpenError::Corrupted(format!("cannot read Mach-O header: {e}")))?;
        if u32_le(&hdr, 0).map_err(OpenError::Corrupted)? != MH_MAGIC_64 {
            return Err(OpenError::Corrupted(
                "not a 64-bit Mach-O executable".into(),
            ));
        }
        let ncmds = u32_le(&hdr, 16).map_err(OpenError::Corrupted)? as usize;
        let sizeofcmds = u32_le(&hdr, 20).map_err(OpenError::Corrupted)? as usize;
        if HEADER_SIZE as u64 + sizeofcmds as u64 > file_len {
            return Err(OpenError::Corrupted(
                "Mach-O load commands extend past EOF".into(),
            ));
        }
        let mut cmds = vec![0u8; sizeofcmds];
        file.read_exact(&mut cmds)
            .map_err(|e| OpenError::Corrupted(format!("cannot read Mach-O load commands: {e}")))?;
        let mut pos = 0usize;
        let mut hd_seg: Option<(u64, u64)> = None;
        for _ in 0..ncmds {
            let cmd = u32_le(&cmds, pos).map_err(OpenError::Corrupted)?;
            let cmdsize = u32_le(&cmds, pos + 4).map_err(OpenError::Corrupted)? as usize;
            if cmdsize < 8 || pos + cmdsize > cmds.len() {
                return Err(OpenError::Corrupted("malformed Mach-O load command".into()));
            }
            let slice = &cmds[pos..pos + cmdsize];
            if cmd == LC_SEGMENT_64 && cmdsize >= SEG64_SIZE {
                let fileoff = u64_le(slice, 40).map_err(OpenError::Corrupted)?;
                let filesize = u64_le(slice, 48).map_err(OpenError::Corrupted)?;
                if fileoff
                    .checked_add(filesize)
                    .is_none_or(|end| end > file_len)
                {
                    return Err(OpenError::Corrupted(
                        "Mach-O segment extends past end of file (executable is truncated)".into(),
                    ));
                }
                if seg_name(slice) == b"__HD" {
                    hd_seg = Some((fileoff, filesize));
                }
            } else if cmd == LC_CODE_SIGNATURE && cmdsize >= LINKEDIT_DATA_CMD_SIZE {
                let dataoff = u64::from(u32_le(slice, 8).map_err(OpenError::Corrupted)?);
                let datasize = u64::from(u32_le(slice, 12).map_err(OpenError::Corrupted)?);
                if dataoff
                    .checked_add(datasize)
                    .is_none_or(|end| end > file_len)
                {
                    return Err(OpenError::Corrupted(
                        "Mach-O code signature extends past end of file (executable is truncated)"
                            .into(),
                    ));
                }
            }
            pos += cmdsize;
        }
        hd_seg.ok_or_else(|| {
            OpenError::NotPackaged(
                "not a standalone hd Mach-O executable (missing __HD segment)".into(),
            )
        })
    }

    /// Injects `[native_image][config_bytes][48B trailer]` into a new 16 KiB-aligned
    /// `__HD` segment immediately before `__LINKEDIT` and writes a fresh ad-hoc
    /// `LC_CODE_SIGNATURE` covering every 4 KiB page.
    pub(super) fn inject_and_sign(
        stub: &[u8],
        native_image: &[u8],
        config_bytes: &[u8],
        payload_hash: u128,
        ident: &str,
    ) -> Result<Vec<u8>, String> {
        if stub.len() < HEADER_SIZE {
            return Err("Mach-O stub is truncated".into());
        }
        let ncmds = u32_le(stub, 16)? as usize;
        let sizeofcmds = u32_le(stub, 20)? as usize;
        let cmds_end = HEADER_SIZE
            .checked_add(sizeofcmds)
            .filter(|&e| e <= stub.len())
            .ok_or("Mach-O load commands extend past stub EOF")?;

        // Parse existing load commands; locate __TEXT, __LINKEDIT, existing LC_CODE_SIGNATURE,
        // and the earliest non-zero section file offset (to verify header padding room).
        let mut commands: Vec<Vec<u8>> = Vec::with_capacity(ncmds + 2);
        let mut pos = HEADER_SIZE;
        let mut linkedit_idx: Option<usize> = None;
        let mut text_fileoff = 0u64;
        let mut text_filesize = 0u64;
        let mut old_sig_off: Option<u64> = None;
        let mut min_section_off = u64::MAX;

        for _ in 0..ncmds {
            let cmd = u32_le(stub, pos)?;
            let cmdsize = u32_le(stub, pos + 4)? as usize;
            if cmdsize < 8 || pos + cmdsize > cmds_end {
                return Err("malformed Mach-O load command in stub".into());
            }
            let slice = &stub[pos..pos + cmdsize];
            pos += cmdsize;
            if cmd == LC_CODE_SIGNATURE {
                old_sig_off = Some(u64::from(u32_le(slice, 8)?));
                continue; // Strip existing signature; we append a fresh one at the end.
            }
            if cmd == LC_SEGMENT_64 && cmdsize >= SEG64_SIZE {
                let name = seg_name(slice);
                if name == b"__HD" {
                    return Err("runtime stub already contains a __HD segment".into());
                }
                if name == TEXT_SEGNAME {
                    text_fileoff = u64_le(slice, 40)?;
                    text_filesize = u64_le(slice, 48)?;
                }
                if name == LINKEDIT_SEGNAME {
                    linkedit_idx = Some(commands.len());
                }
                let nsects = u32_le(slice, 64)? as usize;
                for s in 0..nsects {
                    let s_off = SEG64_SIZE + s * SECT64_SIZE;
                    if s_off + SECT64_SIZE <= slice.len() {
                        let file_off = u64::from(u32_le(slice, s_off + 48)?);
                        if file_off > 0 && file_off < min_section_off {
                            min_section_off = file_off;
                        }
                    }
                }
            }
            commands.push(slice.to_vec());
        }

        let linkedit_idx = linkedit_idx.ok_or("Mach-O runtime stub has no __LINKEDIT segment")?;
        let linkedit_vmaddr = u64_le(&commands[linkedit_idx], 24)?;
        let linkedit_fileoff = u64_le(&commands[linkedit_idx], 40)?;
        let linkedit_filesize = u64_le(&commands[linkedit_idx], 48)?;
        if !linkedit_fileoff.is_multiple_of(MACHO_ALIGN)
            || !linkedit_vmaddr.is_multiple_of(MACHO_ALIGN)
        {
            return Err("Mach-O __LINKEDIT is not 16 KiB aligned".into());
        }
        // End of real __LINKEDIT data (before any stripped LC_CODE_SIGNATURE).
        let linkedit_end = old_sig_off
            .filter(|&off| off >= linkedit_fileoff && off <= stub.len() as u64)
            .unwrap_or(
                linkedit_fileoff
                    .checked_add(linkedit_filesize)
                    .ok_or("__LINKEDIT end overflows")?,
            );
        if linkedit_end > stub.len() as u64 {
            return Err("Mach-O __LINKEDIT extends past stub EOF".into());
        }
        let linkedit_bytes = &stub[linkedit_fileoff as usize..linkedit_end as usize];

        // Compute __HD segment layout: starts at `linkedit_fileoff` (already 16 KiB aligned).
        // Put the 48B trailer at the very end of the 16 KiB-aligned __HD segment so
        // `open_embedded` finds it at `seg_off + seg_size - 48`.
        let raw_payload_len = (native_image.len() as u64)
            .checked_add(config_bytes.len() as u64)
            .and_then(|n| n.checked_add(TRAILER_LEN as u64))
            .ok_or("standalone payload size overflows")?;
        let hd_seg_size = raw_payload_len
            .checked_next_multiple_of(MACHO_ALIGN)
            .ok_or("Mach-O __HD segment size overflows")?;
        let shift_u32 = u32::try_from(hd_seg_size)
            .map_err(|_| "standalone payload exceeds 4 GiB Mach-O limit")?;

        // Build __HD LC_SEGMENT_64 command.
        let mut hd_cmd = vec![0u8; SEG64_SIZE];
        put_u32_le(&mut hd_cmd, 0, LC_SEGMENT_64);
        put_u32_le(&mut hd_cmd, 4, SEG64_SIZE as u32);
        hd_cmd[8..24].copy_from_slice(&HD_SEGNAME);
        put_u64_le(&mut hd_cmd, 24, linkedit_vmaddr);
        put_u64_le(&mut hd_cmd, 32, hd_seg_size);
        put_u64_le(&mut hd_cmd, 40, linkedit_fileoff);
        put_u64_le(&mut hd_cmd, 48, hd_seg_size);
        put_u32_le(&mut hd_cmd, 56, VM_PROT_READ | VM_PROT_EXECUTE);
        put_u32_le(&mut hd_cmd, 60, VM_PROT_READ);
        put_u32_le(&mut hd_cmd, 64, 0); // nsects
        put_u32_le(&mut hd_cmd, 68, 0); // flags

        // Shift __LINKEDIT and all linkedit-referencing load commands forward by `hd_seg_size`.
        let new_linkedit_vmaddr = linkedit_vmaddr
            .checked_add(hd_seg_size)
            .ok_or("Mach-O vmaddr overflows")?;
        let new_linkedit_fileoff = linkedit_fileoff
            .checked_add(hd_seg_size)
            .ok_or("Mach-O fileoff overflows")?;

        let shift_field = |cmd: &mut [u8], off: usize| -> Result<(), String> {
            let val = u32_le(cmd, off)?;
            if u64::from(val) >= linkedit_fileoff {
                let updated = val
                    .checked_add(shift_u32)
                    .ok_or("Mach-O linkedit offset overflows u32")?;
                put_u32_le(cmd, off, updated);
            }
            Ok(())
        };

        for cmd in &mut commands {
            let kind = u32_le(cmd, 0)?;
            match kind {
                LC_SYMTAB => {
                    shift_field(cmd, 8)?; // symoff
                    shift_field(cmd, 16)?; // stroff
                }
                LC_DYSYMTAB => {
                    for field in [32, 40, 48, 56, 64, 72] {
                        shift_field(cmd, field)?;
                    }
                }
                LC_DYLD_INFO | LC_DYLD_INFO_ONLY => {
                    for field in [8, 16, 24, 32, 40] {
                        shift_field(cmd, field)?;
                    }
                }
                LC_SEGMENT_SPLIT_INFO
                | LC_FUNCTION_STARTS
                | LC_DATA_IN_CODE
                | LC_DYLIB_CODE_SIGN_DRS
                | LC_LINKER_OPTIMIZATION_HINT
                | LC_DYLD_EXPORTS_TRIE
                | LC_DYLD_CHAINED_FIXUPS => {
                    shift_field(cmd, 8)?; // dataoff
                }
                _ => {}
            }
        }

        // Compute where LC_CODE_SIGNATURE will start (16-byte aligned after __LINKEDIT data).
        let sig_fileoff = (new_linkedit_fileoff + linkedit_bytes.len() as u64)
            .checked_next_multiple_of(16)
            .ok_or("Mach-O signature offset overflows")?;
        let sig_fileoff_u32 =
            u32::try_from(sig_fileoff).map_err(|_| "Mach-O signature offset exceeds u32")?;
        let sig_ident = if ident.is_empty() { "hd-app" } else { ident };
        let sig_size = codesign_size(sig_fileoff, sig_ident);
        let new_linkedit_filesize = (sig_fileoff - new_linkedit_fileoff) + sig_size as u64;
        let new_linkedit_vmsize = new_linkedit_filesize
            .checked_next_multiple_of(MACHO_ALIGN)
            .ok_or("Mach-O __LINKEDIT vmsize overflows")?;

        // Update __LINKEDIT command.
        put_u64_le(&mut commands[linkedit_idx], 24, new_linkedit_vmaddr);
        put_u64_le(&mut commands[linkedit_idx], 32, new_linkedit_vmsize);
        put_u64_le(&mut commands[linkedit_idx], 40, new_linkedit_fileoff);
        put_u64_le(&mut commands[linkedit_idx], 48, new_linkedit_filesize);

        // Insert __HD immediately before __LINKEDIT.
        commands.insert(linkedit_idx, hd_cmd);

        // Append fresh LC_CODE_SIGNATURE command.
        let mut sig_cmd = vec![0u8; LINKEDIT_DATA_CMD_SIZE];
        put_u32_le(&mut sig_cmd, 0, LC_CODE_SIGNATURE);
        put_u32_le(&mut sig_cmd, 4, LINKEDIT_DATA_CMD_SIZE as u32);
        put_u32_le(&mut sig_cmd, 8, sig_fileoff_u32);
        put_u32_le(&mut sig_cmd, 12, sig_size as u32);
        commands.push(sig_cmd);

        let new_sizeofcmds: usize = commands.iter().map(Vec::len).sum();
        if HEADER_SIZE as u64 + new_sizeofcmds as u64 > min_section_off {
            return Err(format!(
                "Mach-O stub header has insufficient padding ({} bytes needed, {} available); rebuild hd-runtime with -Wl,-headerpad_max_install_names",
                HEADER_SIZE + new_sizeofcmds,
                min_section_off
            ));
        }

        // Assemble output binary up to `sig_fileoff`.
        let total_size = usize::try_from(sig_fileoff)
            .map_err(|_| "Mach-O size overflows")?
            .checked_add(sig_size)
            .ok_or("Mach-O size overflows")?;
        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(&stub[..linkedit_fileoff as usize]);

        // Rewrite mach_header_64 + load commands (zeroing any old command tail first).
        put_u32_le(&mut out, 16, commands.len() as u32);
        put_u32_le(&mut out, 20, new_sizeofcmds as u32);
        let clear_end = (HEADER_SIZE + sizeofcmds).max(HEADER_SIZE + new_sizeofcmds);
        out[HEADER_SIZE..clear_end].fill(0);
        let mut cursor = HEADER_SIZE;
        for cmd in &commands {
            out[cursor..cursor + cmd.len()].copy_from_slice(cmd);
            cursor += cmd.len();
        }

        // Write __HD segment: [native_image][config_bytes][zero pad][48B trailer].
        debug_assert_eq!(out.len() as u64, linkedit_fileoff);
        out.extend_from_slice(native_image);
        out.extend_from_slice(config_bytes);
        let trailer_abs = linkedit_fileoff + hd_seg_size - TRAILER_LEN as u64;
        out.resize(trailer_abs as usize, 0);
        let trailer = Trailer {
            payload_offset: linkedit_fileoff,
            native_len: native_image.len() as u64,
            config_len: config_bytes.len() as u64,
            payload_hash,
        };
        out.extend_from_slice(&trailer.encode());
        debug_assert_eq!(out.len() as u64, new_linkedit_fileoff);

        // Write __LINKEDIT data + 16-byte padding to `sig_fileoff`.
        out.extend_from_slice(linkedit_bytes);
        out.resize(sig_fileoff as usize, 0);

        // Compute and append ad-hoc LC_CODE_SIGNATURE SuperBlob over `out[..sig_fileoff]`.
        let sig_blob = build_codesign(&out, sig_ident, text_fileoff, text_filesize);
        debug_assert_eq!(sig_blob.len(), sig_size);
        out.extend_from_slice(&sig_blob);
        Ok(out)
    }

    const CS_PAGE_SIZE: usize = 4096;
    const CS_PAGE_SHIFT: u8 = 12;
    const CSMAGIC_EMBEDDED_SIGNATURE: u32 = 0xFADE_0CC0;
    const CSMAGIC_CODEDIRECTORY: u32 = 0xFADE_0C02;
    const CSSLOT_CODEDIRECTORY: u32 = 0;
    const CS_VERSION: u32 = 0x0002_0400;
    const CS_ADHOC: u32 = 0x0000_0002;
    const CS_LINKER_SIGNED: u32 = 0x0002_0000;
    const CS_HASHTYPE_SHA256: u8 = 2;
    const CS_EXECSEG_MAIN_BINARY: u64 = 1;
    const SUPERBLOB_SIZE: usize = 20;
    const CD_HEADER_SIZE: usize = 88;

    fn codesign_size(code_limit: u64, ident: &str) -> usize {
        let slots = code_limit.div_ceil(CS_PAGE_SIZE as u64) as usize;
        SUPERBLOB_SIZE + CD_HEADER_SIZE + ident.len() + 1 + slots * 32
    }

    /// Builds an Apple ad-hoc `LC_CODE_SIGNATURE` `SuperBlob` (`CS_ADHOC | CS_LINKER_SIGNED`)
    /// matching Go's `cmd/internal/codesign`.
    fn build_codesign(data: &[u8], ident: &str, text_off: u64, text_size: u64) -> Vec<u8> {
        let code_limit = data.len() as u64;
        let slots = code_limit.div_ceil(CS_PAGE_SIZE as u64) as u32;
        let ident_bytes = ident.as_bytes();
        let hash_offset = (CD_HEADER_SIZE + ident_bytes.len() + 1) as u32;
        let cd_len = hash_offset + slots * 32;
        let total_len = SUPERBLOB_SIZE as u32 + cd_len;

        let mut out = Vec::with_capacity(total_len as usize);
        let push_be32 = |buf: &mut Vec<u8>, v: u32| buf.extend_from_slice(&v.to_be_bytes());
        let push_be64 = |buf: &mut Vec<u8>, v: u64| buf.extend_from_slice(&v.to_be_bytes());

        // SuperBlob (12 bytes) + 1 BlobIndex (8 bytes)
        push_be32(&mut out, CSMAGIC_EMBEDDED_SIGNATURE);
        push_be32(&mut out, total_len);
        push_be32(&mut out, 1);
        push_be32(&mut out, CSSLOT_CODEDIRECTORY);
        push_be32(&mut out, SUPERBLOB_SIZE as u32);

        // CodeDirectory header (88 bytes)
        push_be32(&mut out, CSMAGIC_CODEDIRECTORY);
        push_be32(&mut out, cd_len);
        push_be32(&mut out, CS_VERSION);
        push_be32(&mut out, CS_ADHOC | CS_LINKER_SIGNED);
        push_be32(&mut out, hash_offset);
        push_be32(&mut out, CD_HEADER_SIZE as u32); // identOffset
        push_be32(&mut out, 0); // nSpecialSlots
        push_be32(&mut out, slots); // nCodeSlots
        push_be32(&mut out, code_limit as u32); // codeLimit
        out.push(32); // hashSize
        out.push(CS_HASHTYPE_SHA256); // hashType
        out.push(0); // platform
        out.push(CS_PAGE_SHIFT); // pageSize (log2(4096))
        push_be32(&mut out, 0); // spare2
        push_be32(&mut out, 0); // scatterOffset
        push_be32(&mut out, 0); // teamOffset
        push_be32(&mut out, 0); // spare3
        push_be64(&mut out, 0); // codeLimit64
        push_be64(&mut out, text_off); // execSegBase
        push_be64(&mut out, text_size); // execSegLimit
        push_be64(&mut out, CS_EXECSEG_MAIN_BINARY); // execSegFlags

        // Identifier (NUL-terminated)
        out.extend_from_slice(ident_bytes);
        out.push(0);

        // SHA-256 hash of each 4 KiB page.
        for chunk in data.chunks(CS_PAGE_SIZE) {
            out.extend_from_slice(&sha256(chunk));
        }
        out
    }

    /// Compact FIPS 180-4 SHA-256 for Mach-O page hashing (no extra crate dependency).
    fn sha256(input: &[u8]) -> [u8; 32] {
        const K: [u32; 64] = [
            0x428a_2f98,
            0x7137_4491,
            0xb5c0_fbcf,
            0xe9b5_dba5,
            0x3956_c25b,
            0x59f1_11f1,
            0x923f_82a4,
            0xab1c_5ed5,
            0xd807_aa98,
            0x1283_5b01,
            0x2431_85be,
            0x550c_7dc3,
            0x72be_5d74,
            0x80de_b1fe,
            0x9bdc_06a7,
            0xc19b_f174,
            0xe49b_69c1,
            0xefbe_4786,
            0x0fc1_9dc6,
            0x240c_a1cc,
            0x2de9_2c6f,
            0x4a74_84aa,
            0x5cb0_a9dc,
            0x76f9_88da,
            0x983e_5152,
            0xa831_c66d,
            0xb003_27c8,
            0xbf59_7fc7,
            0xc6e0_0bf3,
            0xd5a7_9147,
            0x06ca_6351,
            0x1429_2967,
            0x27b7_0a85,
            0x2e1b_2138,
            0x4d2c_6dfc,
            0x5338_0d13,
            0x650a_7354,
            0x766a_0abb,
            0x81c2_c92e,
            0x9272_2c85,
            0xa2bf_e8a1,
            0xa81a_664b,
            0xc24b_8b70,
            0xc76c_51a3,
            0xd192_e819,
            0xd699_0624,
            0xf40e_3585,
            0x106a_a070,
            0x19a4_c116,
            0x1e37_6c08,
            0x2748_774c,
            0x34b0_bcb5,
            0x391c_0cb3,
            0x4ed8_aa4a,
            0x5b9c_ca4f,
            0x682e_6ff3,
            0x748f_82ee,
            0x78a5_636f,
            0x84c8_7814,
            0x8cc7_0208,
            0x90be_fffa,
            0xa450_6ceb,
            0xbef9_a3f7,
            0xc671_78f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09_e667,
            0xbb67_ae85,
            0x3c6e_f372,
            0xa54f_f53a,
            0x510e_527f,
            0x9b05_688c,
            0x1f83_d9ab,
            0x5be0_cd19,
        ];
        let compress = |h: &mut [u32; 8], block: &[u8; 64]| {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    block[4 * i],
                    block[4 * i + 1],
                    block[4 * i + 2],
                    block[4 * i + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let t1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let t2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(t1);
                d = c;
                c = b;
                b = a;
                a = t1.wrapping_add(t2);
            }
            for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
                *slot = slot.wrapping_add(delta);
            }
        };

        let (chunks, rem) = input.as_chunks::<64>();
        for chunk in chunks {
            compress(&mut h, chunk);
        }
        let mut tail = [0u8; 128];
        tail[..rem.len()].copy_from_slice(rem);
        tail[rem.len()] = 0x80;
        let bit_len = (input.len() as u64).wrapping_mul(8);
        let pad_len = if rem.len() < 56 { 64 } else { 128 };
        tail[pad_len - 8..pad_len].copy_from_slice(&bit_len.to_be_bytes());
        compress(&mut h, tail[..64].try_into().expect("64 bytes"));
        if pad_len == 128 {
            compress(&mut h, tail[64..128].try_into().expect("64 bytes"));
        }

        let mut out = [0u8; 32];
        for (i, word) in h.into_iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}
