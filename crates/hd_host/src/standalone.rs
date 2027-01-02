//! What a standalone executable does with the program that it holds, which
//! `selfhost/src/native/executable.hd` put there.
//!
//! Layout inside the container (ELF EOF overlay, PE EOF overlay, or Mach-O
//! `__HD` segment):
//!
//! ```text
//! [native image (HDNATIV2), page-aligned][config wire][optional frames image]
//! [optional serving image, page-aligned][pad][64B trailer]
//! ```
//!
//! Trailer (64 bytes, little-endian):
//! - `payload_offset: u64` — absolute file offset of the embedded native image
//! - `native_len: u64` — length of the embedded native image (including 40B `HDNATIV2` tail)
//! - `config_len: u64` — length of the encoded [`StandaloneConfig`]
//! - `frames_offset: u64` — absolute file offset of the optional `frames.native` panic stage (0 if none)
//! - `frames_len: u64` — length of the optional `frames.native` panic stage (0 if none)
//! - `serving_offset: u64` — absolute file offset of the optional image that serves the calls
//!   of a program over a Wasm memory (`served.rs`; 0 if none)
//! - `serving_len: u64` — length of that image (0 if none)
//! - `magic: [u8; 8]` — `b"HDEXEC03"`
//!
//! Startup cost: one `open` (`/proc/self/exe` on Linux, `current_exe()`
//! elsewhere), one 64-byte trailer read (plus one <= 4 KiB header read on
//! Mach-O to locate `__HD`), one small `config` read, and one zero-copy `mmap`
//! of the `.native` image. The optional `frames` panic line-table stage is
//! never read or mapped unless the guest panics, and the serving image not unless
//! the program uses the network or starts a child.

#![allow(
    clippy::cast_possible_truncation,
    reason = "standalone packaging targets 64-bit hosts and validates 4 GiB Mach-O bounds before casting"
)]

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_run::{Consent, Grants, Limit, RunEnd, artifact::Native};

use crate::native::c::Library as CLibrary;

/// Trailer magic identifying a standalone `hd` executable (version 3).
const MAGIC: &[u8; 8] = b"HDEXEC03";

/// Fixed trailer length:
/// `payload_offset(8) + native_len(8) + config_len(8) + frames_offset(8) + frames_len(8) +
/// serving_offset(8) + serving_len(8) + magic(8)`.
const TRAILER_LEN: usize = 64;

/// Alignment for Mach-O 64-bit segments (arm64 macOS 16 KiB pages).
const MACHO_ALIGN: u64 = 16_384;

/// Config wire format version.
const CONFIG_VERSION: u8 = 2;

/// Build-time runtime configuration embedded beside the program's `.native` image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StandaloneConfig {
    /// Program name reported by `Args.program`.
    pub program: String,
    /// Resolved capability grants (`limits` and manifest `consent`).
    pub grants: Grants,
    /// Optional wall-clock limit in milliseconds.
    pub wall_ms: Option<u64>,
    /// Digest of the build-time config inputs (grants, program name, C libraries),
    /// used by `hd build` to skip repacking while keeping `Native.key` code-only
    /// so `hd run --release` can reuse the embedded image (`cli.run.native-release`).
    pub config_key: Hash128,
    /// Digest of the runtime stub and `frames` stage used when packaging.
    pub stub_key: Hash128,
    /// Precomputed `cli.cap.total.refuse` startup refusal computed by
    /// `selfhost/src/command/denied.hd` at build time (zero duplicate Rust logic).
    pub denied_message: Option<String>,
    /// Resolved C-provider shared libraries for C-bound `@host` traits.
    pub c_libraries: Vec<CLibrary>,
}

impl StandaloneConfig {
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
        let config_key = r.hash();
        let stub_key = r.hash();
        let has_denied = r.u8();
        let denied_message = match has_denied {
            0 => None,
            1 => Some(r.str().to_owned()),
            _ => return Err("malformed standalone denied capability message".into()),
        };
        let c_count = r.count();
        let mut c_libraries = Vec::with_capacity(c_count.min(256));
        for _ in 0..c_count {
            let module = r.str().to_owned();
            let path = PathBuf::from(r.str());
            let name = r.str().to_owned();
            let package = r.str().to_owned();
            let triple = r.str().to_owned();
            c_libraries.push(CLibrary {
                module,
                path,
                name,
                package,
                triple,
            });
        }
        if !r.ok() || !r.at_end() {
            return Err("truncated or trailing standalone executable config".into());
        }
        let mut grants = Grants::with_limits(limits);
        grants.consent = Consent::from_iter(consent_entries);
        Ok(Self {
            program,
            grants,
            wall_ms,
            config_key,
            stub_key,
            denied_message,
            c_libraries,
        })
    }
}

/// An opened standalone executable payload ready to run.
pub struct Embedded {
    pub native: Native,
    pub config: StandaloneConfig,
    /// Absolute `(offset, len)` of the optional `frames.native` panic stage
    /// inside `native.file()`, validated at open time and read lazily on panic.
    frames_range: Option<(u64, u64)>,
    /// The same of the optional image that serves the program's system calls.
    serving_range: Option<(u64, u64)>,
}

impl Embedded {
    /// The embedded image that serves the program's system calls, if it has one.
    ///
    /// cost: the image's tail and startup metadata.
    pub fn serving(&self) -> Result<Option<Native>, String> {
        let Some((offset, len)) = self.serving_range else {
            return Ok(None);
        };
        Native::open_range(self.native.file()?, offset, len).map(Some)
    }

    /// The embedded image of the program that names a panic's frames, if it has one.
    /// Only a panic asks for it.
    ///
    /// cost: one read of the image, which lies at no page's start.
    pub fn frames(&self) -> Result<Option<Native>, String> {
        let Some((offset, len)) = self.frames_range else {
            return Ok(None);
        };
        let len = usize::try_from(len).map_err(|_| "standalone frames image too large")?;
        let (mut file, mut image) = (self.native.file()?, vec![0; len]);
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut image))
            .map_err(|e| format!("cannot read the image that names a panic's frames: {e}"))?;
        Native::from_bytes(image).map(Some)
    }
}

/// Why [`open_embedded`] did not find a runnable embedded payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The executable is a bare `hd-runtime` stub with no embedded payload
    /// (missing Mach-O `__HD` segment or ELF/PE `HDEXEC03` trailer).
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

/// Parsed 64-byte trailer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trailer {
    payload_offset: u64,
    native_len: u64,
    config_len: u64,
    frames_offset: u64,
    frames_len: u64,
    serving_offset: u64,
    serving_len: u64,
}

impl Trailer {
    fn decode(bytes: &[u8; TRAILER_LEN]) -> Result<Self, String> {
        let words = bytes.as_chunks::<8>().0;
        if &words[7] != MAGIC {
            return Err("not a standalone hd executable (missing trailer magic)".into());
        }
        let word = |at: usize| u64::from_le_bytes(words[at]);
        Ok(Self {
            payload_offset: word(0),
            native_len: word(1),
            config_len: word(2),
            frames_offset: word(3),
            frames_len: word(4),
            serving_offset: word(5),
            serving_len: word(6),
        })
    }
}

/// Opens the currently running executable for reading embedded payloads.
///
/// On Linux, opens `/proc/self/exe` directly so an atomic rename replacing the
/// binary during startup still reads the running inode.
pub fn open_self() -> Result<Embedded, OpenError> {
    #[cfg(target_os = "linux")]
    {
        open_embedded(Path::new("/proc/self/exe"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let exe = std::env::current_exe()
            .map_err(|why| OpenError::Corrupted(format!("cannot locate executable: {why}")))?;
        open_embedded(&exe)
    }
}

/// Entry point of a standalone runtime stub: `hd-runtime` with the network's
/// providers, `hd-runtime-offline` without them (`network.rs`).
///
/// Never falls back to executing `argv[1]`: an unpackaged or stripped binary
/// exits with status 101 and an error message.
pub fn runtime_main(network: crate::Network) -> ExitCode {
    let embedded = open_self();
    #[cfg(unix)]
    if embedded
        .as_ref()
        .is_ok_and(|embedded| embedded.serving_range.is_some())
    {
        crate::served::offer(own_serving);
    }
    run(embedded, std::env::args().skip(1).collect(), network)
}

/// Runs the program that [`pack`] made the file `path` of, with the arguments `args`, to
/// its end in this process.
#[cfg(feature = "compiler")]
pub fn run_packed(path: &Path, args: Vec<String>) -> ExitCode {
    run(open_embedded(path), args, crate::Network::ALL)
}

#[allow(unsafe_code)]
fn run(
    embedded: Result<Embedded, OpenError>,
    args: Vec<String>,
    network: crate::Network,
) -> ExitCode {
    let embedded = match embedded {
        Ok(embedded) => embedded,
        Err(OpenError::NotPackaged(why) | OpenError::Corrupted(why)) => {
            eprintln!("error: {why}");
            return ExitCode::from(101);
        }
    };
    if let Some(refusal) = &embedded.config.denied_message {
        eprint!("{refusal}");
        if !refusal.ends_with('\n') {
            eprintln!();
        }
        return ExitCode::from(101);
    }
    let setup = hd_run::HostSetup {
        grants: embedded.config.grants.clone(),
        limits: hd_run::Limits {
            fuel: None,
            wall_ms: embedded.config.wall_ms,
        },
        args,
        program: embedded.config.program.clone(),
    };
    // SAFETY: `embedded.native` is embedded in this signed/validated executable
    // and held open across the run.
    let ended = unsafe {
        crate::run::run_native_for_exit(
            &embedded.native,
            &setup,
            crate::HostIo::process(),
            &options(network, &embedded.config.c_libraries),
        )
    };
    let ended = match ended {
        Ok(ended) => ended,
        Err(why) => {
            eprintln!("error: {why}");
            return ExitCode::from(101);
        }
    };
    match ended.report(|s| eprint!("{s}")) {
        Ok(code) => {
            if let RunEnd::Panic { frames, .. } = &ended
                && !frames.is_empty()
                && let Err(why) = print_panic_frames(&embedded, frames)
            {
                eprintln!("warning: cannot read panic line table: {why}");
            }
            ExitCode::from(code)
        }
        Err(why) => {
            eprintln!("error: {why}");
            ExitCode::from(101)
        }
    }
}

/// How an executable runs a program.
fn options(network: crate::Network, c: &[CLibrary]) -> crate::RunOptions<'_> {
    // Each field by name: `RunOptions::default()` names the network's providers,
    // and the linker would keep them in the stub without them.
    crate::RunOptions {
        profile: crate::RuntimeProfile::Default,
        cancel: None,
        #[cfg(feature = "compiler")]
        sample: None,
        network,
        c,
        engine: None,
        bindings: None,
        of_hd: false,
        ends_with_thread: None,
        #[cfg(unix)]
        serving: None,
    }
}

/// The image in this executable that serves its system calls.
#[cfg(unix)]
fn own_serving() -> Result<Native, String> {
    let embedded = open_self().map_err(|why| why.to_string())?;
    embedded
        .serving()?
        .ok_or_else(|| "the executable has no image that serves system calls".into())
}

/// Opens the embedded native image and configuration from `exe_path`.
///
/// Supports ELF, PE (EOF trailer), and 64-bit Mach-O (`__HD` segment).
/// Refuses cut or corrupted files via checked bounds and magic checks before
/// any code is mapped.
///
/// cost: O(1) header/trailer reads + `config_len` + startup metadata read;
/// never reads the optional `frames` panic stage or hashes the executable at startup.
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
    let config_end = config_start
        .checked_add(trailer.config_len)
        .ok_or_else(|| {
            OpenError::Corrupted("standalone executable config length overflows".into())
        })?;
    if trailer.native_len == 0 || config_end > trailer_pos {
        return Err(OpenError::Corrupted(
            "standalone executable payload is truncated or out of bounds".into(),
        ));
    }

    // Each optional part has a place after the one before it, and none has neither.
    let part = |what: &str, offset: u64, len: u64, from: u64| {
        if (offset, len) == (0, 0) {
            return Ok(None);
        }
        let end = offset.checked_add(len);
        if len == 0 || offset < from || end.is_none_or(|end| end > trailer_pos) {
            return Err(OpenError::Corrupted(format!(
                "standalone executable {what} is truncated or out of bounds"
            )));
        }
        Ok(Some((offset, len)))
    };
    let frames_range = part(
        "frames stage",
        trailer.frames_offset,
        trailer.frames_len,
        config_end,
    )?;
    let frames_end = frames_range.map_or(config_end, |(offset, len)| offset + len);
    let serving_range = part(
        "serving image",
        trailer.serving_offset,
        trailer.serving_len,
        frames_end,
    )?;
    if !trailer.serving_offset.is_multiple_of(required_align) {
        return Err(OpenError::Corrupted(
            "standalone executable serving image is unaligned".into(),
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
    Ok(Embedded {
        native,
        config,
        frames_range,
        serving_range,
    })
}

/// Has the program that `embedded` holds for it print `frames`, each with its file and
/// line (`selfhost/src/bin/frames_stage.hd`), after the report of the panic.
///
/// cost: the tables of the whole program, which only a panic reads.
#[allow(unsafe_code)]
fn print_panic_frames(embedded: &Embedded, frames: &[hd_run::RawFrame]) -> Result<(), String> {
    let Some(program) = embedded.frames()? else {
        return Ok(());
    };
    let mut job = Writer::default();
    job.blob(&embedded.native.full_metadata()?);
    job.len_of(frames);
    for (func, off) in frames {
        job.u32(*func);
        job.u32(*off);
    }
    let setup = hd_run::HostSetup {
        grants: Grants::default(),
        limits: hd_run::Limits::default(),
        // It reads the job where it is, in this process.
        args: [job.bytes.as_ptr().addr(), job.bytes.len()]
            .map(|number| number.to_string())
            .into(),
        program: "frames".into(),
    };
    // SAFETY: `hd` put the image beside the program's in this executable, and the job
    // stays until the run has ended.
    let ended = unsafe {
        crate::run::run_native_for_exit(
            &program,
            &setup,
            crate::HostIo::process(),
            &options(crate::Network::NONE, &[]),
        )
    }?;
    match ended {
        RunEnd::Exit(0) => Ok(()),
        ended => Err(format!("its program ended: {ended:?}")),
    }
}

// ---------------------------------------------------------------------------
// 64-bit Mach-O segment locator
// ---------------------------------------------------------------------------

mod macho {
    use std::fs::File;
    use std::io::{Read as _, Seek as _, SeekFrom};

    pub(super) const MH_MAGIC_64: u32 = 0xFEED_FACF;
    const HEADER_SIZE: usize = 32;
    const SEG64_SIZE: usize = 72;
    const LINKEDIT_DATA_CMD_SIZE: usize = 16;

    const LC_SEGMENT_64: u32 = 0x19;
    const LC_CODE_SIGNATURE: u32 = 0x1D;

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

    fn seg_name(cmd: &[u8]) -> &[u8] {
        let raw = &cmd[8..24];
        let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        &raw[..end]
    }

    /// Reads the Mach-O header and load commands from `file` to locate the
    /// `__HD` segment's `(fileoff, filesize)` and validate all segment and
    /// code-signature bounds against `file_len`.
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
}
