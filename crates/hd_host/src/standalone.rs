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
use hd_run::{Consent, Grants, Instance as _, Limit, RunEnd, artifact::Native};

use crate::native::c::Library as CLibrary;

/// Trailer magic identifying a standalone `hd` executable (version 3).
const MAGIC: &[u8; 8] = b"HDEXEC03";

/// Fixed trailer length:
/// `payload_offset(8) + native_len(8) + config_len(8) + frames_offset(8) + frames_len(8) +
/// serving_offset(8) + serving_len(8) + magic(8)`.
const TRAILER_LEN: usize = 64;

/// Alignment for ELF and PE payloads: 64 KiB covers both 4 KiB and 64 KiB
/// Linux arm64 kernels as well as Windows `MapViewOfFile` allocation granularity.
#[cfg(feature = "compiler")]
const ELF_PE_ALIGN: u64 = 65_536;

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
    /// Encodes this configuration into `hd_base::wire` bytes.
    ///
    /// cost: linear in grant and C-library entries.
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
        w.hash(self.config_key);
        w.hash(self.stub_key);
        match &self.denied_message {
            Some(msg) => {
                w.u8(1);
                w.str(msg);
            }
            None => w.u8(0),
        }
        w.len_of(&self.c_libraries);
        for lib in &self.c_libraries {
            w.str(&lib.module);
            w.str(&lib.path.to_string_lossy());
            w.str(&lib.name);
            w.str(&lib.package);
            w.str(&lib.triple);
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

    /// Lazily reads the embedded `frames.native` panic line-table stage bytes.
    /// Never called during normal (non-panicking) execution.
    ///
    /// cost: one seek and one read of `frames_len` bytes, only on panic.
    pub fn read_frames(&self) -> Result<Option<Vec<u8>>, String> {
        let Some((offset, len)) = self.frames_range else {
            return Ok(None);
        };
        let len_usize = usize::try_from(len).map_err(|_| "standalone frames image too large")?;
        let mut file = self.native.file()?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| format!("cannot seek to panic frames stage: {e}"))?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(len_usize)
            .map_err(|e| format!("cannot allocate panic frames buffer: {e}"))?;
        buf.resize(len_usize, 0);
        file.read_exact(&mut buf)
            .map_err(|e| format!("cannot read panic frames stage: {e}"))?;
        Ok(Some(buf))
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
    #[cfg(feature = "compiler")]
    fn encode(&self) -> [u8; TRAILER_LEN] {
        let words = [
            self.payload_offset,
            self.native_len,
            self.config_len,
            self.frames_offset,
            self.frames_len,
            self.serving_offset,
            self.serving_len,
            u64::from_le_bytes(*MAGIC),
        ];
        let mut out = [0u8; TRAILER_LEN];
        for (place, word) in out.as_chunks_mut::<8>().0.iter_mut().zip(words) {
            *place = word.to_le_bytes();
        }
        out
    }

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

/// The images of an executable: the program's, and two that may be empty.
#[cfg(feature = "compiler")]
#[derive(Clone, Copy, Debug)]
pub struct Images<'a> {
    pub native: &'a [u8],
    /// What prints the line table of a panic.
    pub frames: &'a [u8],
    /// What serves the network and the children of a program that may not call the system itself
    /// ([`crate::Network::is_served`]).
    pub serving: &'a [u8],
}

#[cfg(feature = "compiler")]
impl Images<'_> {
    /// Where each part goes if the program's image goes at `payload_offset`, and
    /// where the last one ends.
    fn place(
        &self,
        payload_offset: u64,
        config: &[u8],
        align: u64,
    ) -> Result<(Trailer, u64), String> {
        let frames = place_after(payload_offset, self.native.len())
            .and_then(|end| place_after(end, config.len()));
        let placed = frames.and_then(|frames| {
            let end = place_after(frames, self.frames.len())?;
            let serving = if self.serving.is_empty() {
                end
            } else {
                end.checked_next_multiple_of(align)?
            };
            Some((frames, serving, place_after(serving, self.serving.len())?))
        });
        let (frames, serving, end) = placed.ok_or("executable size overflows")?;
        let trailer = Trailer {
            payload_offset,
            native_len: self.native.len() as u64,
            config_len: config.len() as u64,
            frames_offset: if self.frames.is_empty() { 0 } else { frames },
            frames_len: self.frames.len() as u64,
            serving_offset: if self.serving.is_empty() { 0 } else { serving },
            serving_len: self.serving.len() as u64,
        };
        Ok((trailer, end))
    }

    /// Writes them after the bytes of `out`, whose length is the offset that
    /// `place` was given for `trailer`.
    fn write(&self, config: &[u8], trailer: &Trailer, out: &mut Vec<u8>) {
        debug_assert_eq!(out.len() as u64, trailer.payload_offset);
        out.extend_from_slice(self.native);
        out.extend_from_slice(config);
        out.extend_from_slice(self.frames);
        if !self.serving.is_empty() {
            out.resize(trailer.serving_offset as usize, 0);
            out.extend_from_slice(self.serving);
        }
    }
}

#[cfg(feature = "compiler")]
fn place_after(start: u64, len: usize) -> Option<u64> {
    start.checked_add(len as u64)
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
    // Each field by name: `RunOptions::default()` names the network's providers,
    // and the linker would keep them in the stub without them.
    let options = crate::RunOptions {
        profile: crate::RuntimeProfile::Default,
        cancel: None,
        #[cfg(feature = "compiler")]
        sample: None,
        network,
        c: &embedded.config.c_libraries,
        engine: None,
        bindings: None,
        of_hd: false,
        ends_with_thread: None,
        #[cfg(unix)]
        serving: None,
    };
    // SAFETY: `embedded.native` is embedded in this signed/validated executable
    // and held open across the run.
    let ended = unsafe {
        crate::run::run_native_for_exit(
            &embedded.native,
            &setup,
            crate::HostIo::process(),
            &options,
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
            {
                match embedded.read_frames() {
                    Ok(Some(stage_bytes)) => {
                        match embedded.native.full_metadata().and_then(|meta| {
                            // SAFETY: `stage_bytes` was embedded alongside this executable.
                            unsafe { format_panic_frames(&stage_bytes, &meta, frames) }
                        }) {
                            Ok(lines) => eprint!("{lines}"),
                            Err(why) => eprintln!("warning: cannot read panic line table: {why}"),
                        }
                    }
                    Ok(None) => {}
                    Err(why) => eprintln!("warning: cannot read panic line table: {why}"),
                }
            }
            ExitCode::from(code)
        }
        Err(why) => {
            eprintln!("error: {why}");
            ExitCode::from(101)
        }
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

/// Packages a prebuilt `hd-runtime` stub with the [`Images`] of a program and its
/// [`StandaloneConfig`] into a single standalone executable.
///
/// - On ELF (`\x7fELF`) and PE (`MZ`): pads the stub to 64 KiB and appends
///   `[native][config][frames][serving][64B trailer]`.
/// - On 64-bit Mach-O (`0xFEEDFACF`): strips any existing `LC_CODE_SIGNATURE`,
///   injects a 16 KiB-aligned `__HD` segment before `__LINKEDIT`, shifts
///   `__LINKEDIT` and all linkedit load-command offsets, and writes a fresh
///   ad-hoc `LC_CODE_SIGNATURE` (SHA-256 per 4 KiB page via `sha2`, caching
///   unchanged stub page hashes) so Apple Silicon starts the binary and
///   `codesign --verify --strict` passes.
///
/// cost: O(stub + images + config) bytes, single linear pass.
#[cfg(feature = "compiler")]
pub fn package(
    runtime_stub: &[u8],
    images: &Images<'_>,
    config: &StandaloneConfig,
) -> Result<Vec<u8>, String> {
    package_cached(runtime_stub, images, config, None)
}

/// A program with its grants, like [`package`] but with no runtime of its own:
/// [`run_packed`] of another process runs it.
///
/// cost: O(images + config) bytes, single linear pass.
#[cfg(feature = "compiler")]
pub fn pack(images: &Images<'_>, config: &StandaloneConfig) -> Result<Vec<u8>, String> {
    appended(&[], images, &config.encode())
}

/// Like [`package`], optionally caching the SHA-256 hashes of the unchanged
/// Mach-O runtime stub pages under `cache_dir` so repeated `hd build`
/// invocations do not re-hash the ~3.6 MiB stub on every edit.
#[cfg(feature = "compiler")]
pub fn package_cached(
    runtime_stub: &[u8],
    images: &Images<'_>,
    config: &StandaloneConfig,
    cache_dir: Option<&Path>,
) -> Result<Vec<u8>, String> {
    if runtime_stub.len() < 4 {
        return Err("runtime stub is too small to be an executable".into());
    }
    if images.native.len() < 40 {
        return Err("native image is too small".into());
    }
    let config_bytes = config.encode();

    let magic4 = u32::from_le_bytes(runtime_stub[0..4].try_into().expect("4 bytes"));
    if magic4 == macho::MH_MAGIC_64 {
        macho::inject_and_sign(
            runtime_stub,
            images,
            &config_bytes,
            &config.program,
            cache_dir,
        )
    } else if runtime_stub.starts_with(b"\x7fELF") || runtime_stub.starts_with(b"MZ") {
        appended(runtime_stub, images, &config_bytes)
    } else {
        Err("unsupported runtime stub binary format (expected ELF, PE, or 64-bit Mach-O)".into())
    }
}

/// `stub`, and the parts of a program after it.
#[cfg(feature = "compiler")]
fn appended(stub: &[u8], images: &Images<'_>, config: &[u8]) -> Result<Vec<u8>, String> {
    let payload_offset = (stub.len() as u64)
        .checked_next_multiple_of(ELF_PE_ALIGN)
        .ok_or("executable size overflows")?;
    let (trailer, end) = images.place(payload_offset, config, ELF_PE_ALIGN)?;
    let total = usize::try_from(end)
        .ok()
        .and_then(|end| end.checked_add(TRAILER_LEN))
        .ok_or("executable size overflows")?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(stub);
    out.resize(payload_offset as usize, 0);
    images.write(config, &trailer, &mut out);
    out.extend_from_slice(&trailer.encode());
    Ok(out)
}

/// The name, without `.exe`, of the runtime stub for a program with these
/// imports, which opens a C library or not: the one without the network's
/// providers, less than half the size, if the program imports none of them. On
/// Linux that one is a static executable in a release, which opens no library.
#[cfg(feature = "compiler")]
#[must_use]
pub fn runtime_name(imports: &[(String, String)], opens_library: bool) -> &'static str {
    let opens = opens_library && cfg!(target_os = "linux");
    if opens || crate::Network::is_used(imports) {
        RUNTIME
    } else {
        RUNTIME_OFFLINE
    }
}

/// The runtime stub that runs any program.
#[cfg(feature = "compiler")]
pub const RUNTIME: &str = "hd-runtime";
/// The runtime stub without the network's providers, for no C library.
#[cfg(feature = "compiler")]
pub const RUNTIME_OFFLINE: &str = "hd-runtime-offline";

/// Locates the prebuilt runtime stub `name` beside `exe_dir`, or the stub that
/// `HD_RUNTIME` names for every program.
///
/// If `HD_RUNTIME` is set (and non-empty) to a path that does not exist or is
/// not a regular file, returns an error immediately instead of falling through.
#[cfg(feature = "compiler")]
pub fn find_runtime_stub(exe_dir: Option<&Path>, name: &str) -> Result<Option<PathBuf>, String> {
    if let Some(env_path) = std::env::var_os("HD_RUNTIME").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(env_path);
        if path.is_file() {
            return Ok(Some(path));
        }
        return Err(format!(
            "HD_RUNTIME points to {}, which does not exist or is not a file",
            path.display()
        ));
    }
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = exe_dir {
        for candidate in [dir.join("lib").join(&name), dir.join(&name)] {
            if candidate.is_file() {
                return Ok(Some(candidate));
            }
        }
    }
    Ok(None)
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

    // Parse the HDNATIV2 tail via `hd_run::artifact::parse_bytes` (single reader).
    let parts = hd_run::artifact::parse_bytes(frames_image)
        .map_err(|why| format!("embedded frames stage is invalid: {why}"))?;

    let contract = hd_host_abi::schema::from_wasm(parts.startup)?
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
    let raw_module = unsafe { hd_engine::Module::deserialize(&engine.engine, parts.code) }
        .map_err(|e| format!("cannot load frames stage: {e:#}"))?;
    let summary = hd_run::validate_startup_metadata(parts.startup)?;
    let package = engine
        .package_for_summary(parts.startup, summary, &raw_module)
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
        process: false,
    };
    let mut inst = engine
        .instantiate_bound(&module, &setup, io, bindings, crate::Network::NONE)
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
// 64-bit Mach-O segment locator (runtime) + segment injector & signer (compiler)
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

    #[cfg(feature = "compiler")]
    pub(super) use pack::inject_and_sign;

    #[cfg(feature = "compiler")]
    mod pack {
        use std::sync::Mutex;

        use hd_base::Hash128;
        use sha2::{Digest as _, Sha256};

        use super::super::{Images, MACHO_ALIGN, TRAILER_LEN};
        use super::{
            HEADER_SIZE, LC_CODE_SIGNATURE, LC_SEGMENT_64, LINKEDIT_DATA_CMD_SIZE, SEG64_SIZE,
            seg_name, u32_le, u64_le,
        };

        const SECT64_SIZE: usize = 80;

        const LC_SYMTAB: u32 = 0x02;
        const LC_DYSYMTAB: u32 = 0x0B;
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

        /// Cached SHA-256 hashes of the unchanged stub pages (`[header_pages..linkedit_page)`)
        /// so repeated packaging in the same `hd` process hashes only page 0 (rewritten
        /// Mach-O header/load commands), `__HD`, and `__LINKEDIT`.
        struct CachedStubPages {
            fingerprint: Hash128,
            start_page: usize,
            end_page: usize,
            hashes: Vec<[u8; 32]>,
        }

        static STUB_PAGE_CACHE: Mutex<Option<CachedStubPages>> = Mutex::new(None);

        fn put_u32_le(b: &mut [u8], off: usize, v: u32) {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }

        fn put_u64_le(b: &mut [u8], off: usize, v: u64) {
            b[off..off + 8].copy_from_slice(&v.to_le_bytes());
        }

        /// Injects `[native][config][frames][serving][pad][64B trailer]`
        /// into a new 16 KiB-aligned `__HD` segment immediately before `__LINKEDIT`
        /// and writes a fresh ad-hoc `LC_CODE_SIGNATURE` covering every 4 KiB page.
        pub(in super::super) fn inject_and_sign(
            stub: &[u8],
            images: &Images<'_>,
            config_bytes: &[u8],
            ident: &str,
            cache_dir: Option<&std::path::Path>,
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

            let linkedit_idx =
                linkedit_idx.ok_or("Mach-O runtime stub has no __LINKEDIT segment")?;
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
            // Put the 64B trailer at the very end of the 16 KiB-aligned __HD segment so
            // `open_embedded` finds it at `seg_off + seg_size - 64`.
            let (trailer, end) = images.place(linkedit_fileoff, config_bytes, MACHO_ALIGN)?;
            let raw_payload_len = (end - linkedit_fileoff)
                .checked_add(TRAILER_LEN as u64)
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
                    "Mach-O stub header has insufficient padding ({} bytes needed, {} available); rebuild hd-runtime with -Wl,-headerpad,0x100",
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

            // Write __HD segment: [native][config][frames][serving][zero pad][64B trailer].
            images.write(config_bytes, &trailer, &mut out);
            let trailer_abs = linkedit_fileoff + hd_seg_size - TRAILER_LEN as u64;
            out.resize(trailer_abs as usize, 0);
            out.extend_from_slice(&trailer.encode());
            debug_assert_eq!(out.len() as u64, new_linkedit_fileoff);

            // Write __LINKEDIT data + 16-byte padding to `sig_fileoff`.
            out.extend_from_slice(linkedit_bytes);
            out.resize(sig_fileoff as usize, 0);

            // Compute and append ad-hoc LC_CODE_SIGNATURE SuperBlob over `out[..sig_fileoff]`.
            let unchanged_start_page = clear_end.div_ceil(CS_PAGE_SIZE);
            let unchanged_end_page = (linkedit_fileoff as usize) / CS_PAGE_SIZE;
            let sig_blob = build_codesign(
                &out,
                sig_ident,
                text_fileoff,
                text_filesize,
                unchanged_start_page,
                unchanged_end_page,
                cache_dir,
            );
            debug_assert_eq!(sig_blob.len(), sig_size);
            out.extend_from_slice(&sig_blob);
            Ok(out)
        }

        fn codesign_size(code_limit: u64, ident: &str) -> usize {
            let slots = code_limit.div_ceil(CS_PAGE_SIZE as u64) as usize;
            SUPERBLOB_SIZE + CD_HEADER_SIZE + ident.len() + 1 + slots * 32
        }

        fn sha256_page(chunk: &[u8]) -> [u8; 32] {
            let mut hasher = Sha256::new();
            hasher.update(chunk);
            hasher.finalize().into()
        }

        /// Builds an Apple ad-hoc `LC_CODE_SIGNATURE` `SuperBlob` (`CS_ADHOC | CS_LINKER_SIGNED`)
        /// matching Go's `cmd/internal/codesign`, reusing cached SHA-256 page hashes for the
        /// unchanged runtime stub pages `[unchanged_start..unchanged_end)`.
        fn build_codesign(
            data: &[u8],
            ident: &str,
            text_off: u64,
            text_size: u64,
            unchanged_start: usize,
            unchanged_end: usize,
            cache_dir: Option<&std::path::Path>,
        ) -> Vec<u8> {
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

            // Reuse cached SHA-256 digests for the unchanged middle pages of the runtime stub.
            let unchanged_slice =
                if unchanged_start < unchanged_end && unchanged_end * CS_PAGE_SIZE <= data.len() {
                    Some(&data[unchanged_start * CS_PAGE_SIZE..unchanged_end * CS_PAGE_SIZE])
                } else {
                    None
                };
            let cached_mid: Option<Vec<[u8; 32]>> = unchanged_slice.map(|region| {
                let fp = hd_base::hash128(region);
                let expected_pages = unchanged_end - unchanged_start;
                let expected_bytes = expected_pages * 32;
                {
                    let guard = STUB_PAGE_CACHE
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(entry) = guard.as_ref()
                        && entry.fingerprint == fp
                        && entry.start_page == unchanged_start
                        && entry.end_page == unchanged_end
                    {
                        return entry.hashes.clone();
                    }
                }
                let disk_path = cache_dir.map(|dir| {
                    dir.join(format!(
                        "stub-pages-{:032x}-{unchanged_start}-{unchanged_end}.bin",
                        fp.0
                    ))
                });
                let hashes: Vec<[u8; 32]> = if let Some(path) = disk_path.as_ref()
                    && let Ok(raw) = std::fs::read(path)
                    && raw.len() == expected_bytes
                {
                    raw.as_chunks::<32>().0.to_vec()
                } else {
                    let computed: Vec<[u8; 32]> =
                        region.chunks(CS_PAGE_SIZE).map(sha256_page).collect();
                    if let Some(path) = disk_path.as_ref() {
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let mut raw = Vec::with_capacity(expected_bytes);
                        for h in &computed {
                            raw.extend_from_slice(h);
                        }
                        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
                        if std::fs::write(&tmp, &raw).is_ok() {
                            let _ = std::fs::rename(&tmp, path);
                        }
                    }
                    computed
                };
                let mut guard = STUB_PAGE_CACHE
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *guard = Some(CachedStubPages {
                    fingerprint: fp,
                    start_page: unchanged_start,
                    end_page: unchanged_end,
                    hashes: hashes.clone(),
                });
                hashes
            });

            // SHA-256 hash of each 4 KiB page.
            for (page_idx, chunk) in data.chunks(CS_PAGE_SIZE).enumerate() {
                if let Some(mid) = cached_mid.as_ref()
                    && page_idx >= unchanged_start
                    && page_idx < unchanged_end
                {
                    out.extend_from_slice(&mid[page_idx - unchanged_start]);
                } else {
                    out.extend_from_slice(&sha256_page(chunk));
                }
            }
            out
        }
    }
}
