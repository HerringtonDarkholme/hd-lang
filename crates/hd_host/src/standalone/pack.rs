//! The writing half of [standalone executables](super), which only the compiler has.

use std::path::{Path, PathBuf};

use hd_base::wire::Writer;
use hd_run::Limit;

use super::{CONFIG_VERSION, MAGIC, StandaloneConfig, TRAILER_LEN, Trailer, macho::MH_MAGIC_64};

/// Alignment for ELF and PE payloads: 64 KiB covers both 4 KiB and 64 KiB
/// Linux arm64 kernels as well as Windows `MapViewOfFile` allocation granularity.
const ELF_PE_ALIGN: u64 = 65_536;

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
}

impl Trailer {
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
}

/// The images of an executable: the program's, and two that may be empty.
#[derive(Clone, Copy, Debug)]
pub struct Images<'a> {
    pub native: &'a [u8],
    /// What prints the line table of a panic.
    pub frames: &'a [u8],
    /// What serves the network and the children of a program that may not call the system itself
    /// ([`crate::Network::is_served`]).
    pub serving: &'a [u8],
}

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

fn place_after(start: u64, len: usize) -> Option<u64> {
    start.checked_add(len as u64)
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
pub fn pack(images: &Images<'_>, config: &StandaloneConfig) -> Result<Vec<u8>, String> {
    appended(&[], images, &config.encode())
}

/// Like [`package`], optionally caching the SHA-256 hashes of the unchanged
/// Mach-O runtime stub pages under `cache_dir` so repeated `hd build`
/// invocations do not re-hash the ~3.6 MiB stub on every edit.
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
    if magic4 == MH_MAGIC_64 {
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
pub const RUNTIME: &str = "hd-runtime";
/// The runtime stub without the network's providers, for no C library.
pub const RUNTIME_OFFLINE: &str = "hd-runtime-offline";

/// Locates the prebuilt runtime stub `name` beside `exe_dir`, or the stub that
/// `HD_RUNTIME` names for every program.
///
/// If `HD_RUNTIME` is set (and non-empty) to a path that does not exist or is
/// not a regular file, returns an error immediately instead of falling through.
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

// 64-bit Mach-O segment injector and signer.
mod macho {
    use std::sync::Mutex;

    use hd_base::Hash128;
    use sha2::{Digest as _, Sha256};

    use super::super::macho::{
        HEADER_SIZE, LC_CODE_SIGNATURE, LC_SEGMENT_64, LINKEDIT_DATA_CMD_SIZE, SEG64_SIZE,
        seg_name, u32_le, u64_le,
    };
    use super::super::{MACHO_ALIGN, TRAILER_LEN};
    use super::Images;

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
    pub(super) fn inject_and_sign(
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
