//! Native trampolines for C provider slots (#2388 step 6,
//! `docs/compiler/native-ffi.md`, "Binding On Wasmtime"). Each distinct C
//! signature gets one small native stub, emitted directly for the host's C
//! calling convention and cached for the life of the process. A trampoline
//! takes the slot's address and its arguments' bits, loads each argument at
//! its own C type, and calls the slot with the target's C calling convention:
//!
//! - `x86_64` non-Windows (System V AMD64): 6 GPRs (`rdi..r9`), 8 XMMs
//!   (`xmm0..xmm7`), remaining arguments in 8-byte stack slots.
//! - `x86_64` Windows (Win64): 4 positional slots (`rcx..r9` or `xmm0..xmm3`),
//!   32-byte shadow space, remaining arguments in 8-byte stack slots, stack
//!   probes every 4 KiB when a frame exceeds a page.
//! - `aarch64` (AAPCS64 / Apple Darwin): 8 GPRs (`x0..x7`), 8 FP registers
//!   (`s0/d0..s7/d7`), remaining arguments in 8-byte slots on Linux or
//!   naturally aligned packed slots on macOS.
//!
//! Prior art: libffi's closure/trampoline stubs and Deno's FFI turbocall; hd
//! only needs scalar primitives (`CType`), so a direct emitter replaces five
//! Cranelift crates with ~350 lines and zero compile-time dependency on
//! Cranelift.
//!
//! Cost. Emitting one signature is one linear pass over `n` parameters, O(n)
//! time and bytes. Each distinct signature compiles at most once per process.
//! A call makes one load per argument and one indirect call: the slot's own
//! arguments, nothing more.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::HashMap;

/// A C parameter's or result's type, as a slot's signature has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CType {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    /// `bool`: one byte, 0 or 1.
    Bool,
    /// A pointer or `size_t`: the target's pointer width.
    Ptr,
}

/// A slot's C signature: its parameters, `self` first, and its result.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Sig {
    pub params: Vec<CType>,
    pub result: Option<CType>,
}

/// One compiled trampoline:
/// `u64 trampoline(const void *slot, const uint64_t *args)`. Argument `k`
/// is in the low bytes of `args[k]`. The result comes back extended to 64
/// bits by its signedness, a float as its bits, and 0 for `void`.
pub struct Trampoline {
    entry: unsafe extern "C" fn(*const c_void, *const u64) -> u64,
    params: usize,
}

/// Executable memory owned for the lifetime of the process.
struct CodeArena {
    /// On macOS `MAP_JIT`, per-thread W^X toggling lets us pack stubs safely
    /// into one mapping without racing with readers. Elsewhere each stub gets
    /// its own immutable RW->RX mapping so concurrent callers never see RW.
    #[cfg(target_os = "macos")]
    active: Option<JitChunk>,
    /// Kept alive for the process lifetime so pointers stay valid.
    chunks: Vec<(*mut u8, usize)>,
}

#[cfg(target_os = "macos")]
struct JitChunk {
    base: *mut u8,
    len: usize,
    used: usize,
}

// SAFETY: executable pages belong to the process and are only mutated under
// the `CACHE` mutex (and with per-thread W^X on macOS).
unsafe impl Send for CodeArena {}

struct Cache {
    arena: CodeArena,
    by_sig: HashMap<Sig, Arc<Trampoline>>,
    /// How many times each signature was compiled, for the tests.
    #[cfg(feature = "testing")]
    compiles: HashMap<Sig, usize>,
    /// The signatures whose compile the tests make fail.
    #[cfg(feature = "testing")]
    refused: hd_base::HashSet<Sig>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

impl Cache {
    fn new() -> Self {
        Self {
            arena: CodeArena {
                #[cfg(target_os = "macos")]
                active: None,
                chunks: Vec::new(),
            },
            by_sig: HashMap::default(),
            #[cfg(feature = "testing")]
            compiles: HashMap::default(),
            #[cfg(feature = "testing")]
            refused: hd_base::HashSet::default(),
        }
    }
}

impl Trampoline {
    /// The trampoline of `sig`, compiled once per process.
    ///
    /// # Errors
    ///
    /// When this host architecture has no trampoline emitter, or executable
    /// memory allocation fails.
    pub fn of(sig: &Sig) -> Result<Arc<Trampoline>, String> {
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        let cache = cache.get_or_insert_with(Cache::new);
        #[cfg(feature = "testing")]
        if cache.refused.contains(sig) {
            return Err(format!(
                "the C call trampoline of {sig:?}: a compile failure the test asked for"
            ));
        }
        if let Some(t) = cache.by_sig.get(sig) {
            return Ok(Arc::clone(t));
        }
        let code = emit(sig).map_err(|why| format!("the C call trampoline of {sig:?}: {why}"))?;
        let ptr = cache
            .arena
            .publish(&code)
            .map_err(|why| format!("the C call trampoline of {sig:?}: {why}"))?;
        // SAFETY: `ptr` points to executable code just emitted for
        // `unsafe extern "C" fn(*const c_void, *const u64) -> u64` in the
        // host's C ABI, and stays mapped for the lifetime of the process.
        let entry = unsafe {
            std::mem::transmute::<*const u8, unsafe extern "C" fn(*const c_void, *const u64) -> u64>(
                ptr,
            )
        };
        let t = Arc::new(Trampoline {
            entry,
            params: sig.params.len(),
        });
        #[cfg(feature = "testing")]
        {
            *cache.compiles.entry(sig.clone()).or_default() += 1;
        }
        cache.by_sig.insert(sig.clone(), Arc::clone(&t));
        Ok(t)
    }

    /// Calls the slot `f` with `args`, one per parameter of the signature.
    ///
    /// # Safety
    ///
    /// `f` is a C function of this trampoline's signature, and each
    /// argument's bits are a value of its parameter's type.
    #[allow(
        clippy::must_use_candidate,
        reason = "a `void` slot's call is made for its effect"
    )]
    pub unsafe fn call(&self, f: *const c_void, args: &[u64]) -> u64 {
        debug_assert_eq!(args.len(), self.params, "a C call's arity");
        // SAFETY: the caller's contract; the trampoline reads exactly
        // `params` words of `args`.
        unsafe { (self.entry)(f, args.as_ptr()) }
    }
}

/// How many times `sig` was compiled in this process.
#[cfg(feature = "testing")]
#[must_use]
pub fn compiles(sig: &Sig) -> usize {
    let cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache
        .as_ref()
        .and_then(|c| c.compiles.get(sig).copied())
        .unwrap_or(0)
}

/// Makes every later compile of `sig` fail, as an unsupported host or failed
/// allocation would.
#[cfg(feature = "testing")]
pub fn refuse(sig: Sig) {
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cache.get_or_insert_with(Cache::new).refused.insert(sig);
}

// ---------------------------------------------------------------------------
// Executable memory publishing (per OS)
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
impl CodeArena {
    fn publish(&mut self, bytes: &[u8]) -> Result<*const u8, String> {
        unsafe extern "C" {
            fn mmap(
                addr: *mut c_void,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                off: i64,
            ) -> *mut c_void;
            fn sysconf(name: i32) -> isize;
            fn pthread_jit_write_protect_np(enabled: i32);
            fn sys_icache_invalidate(start: *mut c_void, len: usize);
        }
        const PROT_READ: i32 = 1;
        const PROT_WRITE: i32 = 2;
        const PROT_EXEC: i32 = 4;
        const MAP_PRIVATE: i32 = 0x0002;
        const MAP_ANON: i32 = 0x1000;
        const MAP_JIT: i32 = 0x0800;
        const SC_PAGESIZE: i32 = 29;
        const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;

        let aligned = bytes.len().next_multiple_of(16);
        let need_new = self
            .active
            .as_ref()
            .is_none_or(|chunk| chunk.used + aligned > chunk.len);
        if need_new {
            // SAFETY: querying OS page size and mapping a fresh anonymous JIT region.
            let page = unsafe {
                usize::try_from(sysconf(SC_PAGESIZE))
                    .unwrap_or(16_384)
                    .max(4096)
            };
            let len = aligned.max(page).next_multiple_of(page);
            let prot = PROT_READ | PROT_WRITE | PROT_EXEC;
            let flags = MAP_PRIVATE | MAP_ANON | MAP_JIT;
            let ptr = unsafe { mmap(std::ptr::null_mut(), len, prot, flags, -1, 0) };
            if ptr == MAP_FAILED || ptr.is_null() {
                return Err("failed to allocate executable JIT memory".into());
            }
            let base = ptr.cast::<u8>();
            self.chunks.push((base, len));
            self.active = Some(JitChunk { base, len, used: 0 });
        }
        let Some(chunk) = self.active.as_mut() else {
            unreachable!("ruled out: populated above")
        };
        // SAFETY: `used + aligned <= len`, and W^X is disabled on this thread
        // only across the copy, followed immediately by icache invalidation.
        unsafe {
            let dst = chunk.base.add(chunk.used);
            pthread_jit_write_protect_np(0);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            pthread_jit_write_protect_np(1);
            sys_icache_invalidate(dst.cast(), bytes.len());
            chunk.used += aligned;
            Ok(dst.cast_const())
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
impl CodeArena {
    fn publish(&mut self, bytes: &[u8]) -> Result<*const u8, String> {
        use rustix::mm::{MapFlags, MprotectFlags, ProtFlags, mmap_anonymous, mprotect};

        let page = rustix::param::page_size().max(4096);
        let len = bytes.len().max(1).next_multiple_of(page);
        // SAFETY: fresh anonymous RW mapping, populated before switching to RX.
        let ptr = unsafe {
            mmap_anonymous(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE,
            )
        }
        .map_err(|e| format!("failed to allocate executable memory: {e}"))?;
        let base = ptr.cast::<u8>();
        // SAFETY: `bytes.len() <= len`, and no other thread has seen `base`.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len());
            #[cfg(target_arch = "aarch64")]
            flush_icache_aarch64(base, bytes.len());
            mprotect(ptr, len, MprotectFlags::READ | MprotectFlags::EXEC)
                .map_err(|e| format!("failed to protect executable memory: {e}"))?;
        }
        self.chunks.push((base, len));
        Ok(base.cast_const())
    }
}

#[cfg(all(unix, not(target_os = "macos"), target_arch = "aarch64"))]
unsafe fn flush_icache_aarch64(start: *const u8, len: usize) {
    use std::arch::asm;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static CTR_EL0: AtomicU64 = AtomicU64::new(0);
    if len == 0 {
        return;
    }
    let mut ctr = CTR_EL0.load(Relaxed);
    if ctr == 0 {
        // SAFETY: CTR_EL0 is readable from EL0 on Linux.
        unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags)) };
        CTR_EL0.store(ctr, Relaxed);
    }
    let idc = ctr & (1 << 28) != 0;
    let dic = ctr & (1 << 29) != 0;
    let dmin_line = 4usize << ((ctr >> 16) & 15);
    let imin_line = 4usize << (ctr & 15);
    let begin = start as usize;
    let end = begin.saturating_add(len);

    if !idc {
        let mut addr = begin & !(dmin_line - 1);
        while addr < end {
            // SAFETY: caller guarantees `[start, start + len)` is mapped.
            unsafe { asm!("dc cvau, {}", in(reg) addr, options(nostack, preserves_flags)) };
            addr = addr.wrapping_add(dmin_line);
        }
    }
    // SAFETY: barrier ordering data cache clean before icache invalidation.
    unsafe { asm!("dsb ish", options(nostack, preserves_flags)) };
    if !dic {
        let mut addr = begin & !(imin_line - 1);
        while addr < end {
            // SAFETY: caller guarantees `[start, start + len)` is mapped.
            unsafe { asm!("ic ivau, {}", in(reg) addr, options(nostack, preserves_flags)) };
            addr = addr.wrapping_add(imin_line);
        }
        // SAFETY: barrier ordering icache invalidation before `isb`.
        unsafe { asm!("dsb ish", options(nostack, preserves_flags)) };
    }
    // SAFETY: synchronizes instruction stream on this core.
    unsafe { asm!("isb", options(nostack, preserves_flags)) };
}

#[cfg(windows)]
impl CodeArena {
    fn publish(&mut self, bytes: &[u8]) -> Result<*const u8, String> {
        unsafe extern "system" {
            fn VirtualAlloc(
                addr: *mut c_void,
                size: usize,
                alloc_type: u32,
                protect: u32,
            ) -> *mut c_void;
            fn VirtualProtect(
                addr: *mut c_void,
                size: usize,
                new_protect: u32,
                old_protect: *mut u32,
            ) -> i32;
            fn GetCurrentProcess() -> *mut c_void;
            fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize)
            -> i32;
        }
        const MEM_COMMIT_RESERVE: u32 = 0x3000;
        const PAGE_READWRITE: u32 = 0x04;
        const PAGE_EXECUTE_READ: u32 = 0x20;

        let len = bytes.len().max(1).next_multiple_of(4096);
        // SAFETY: fresh RW virtual allocation, populated then switched to RX.
        let ptr = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                len,
                MEM_COMMIT_RESERVE,
                PAGE_READWRITE,
            )
        };
        if ptr.is_null() {
            return Err("failed to allocate executable memory".into());
        }
        let base = ptr.cast::<u8>();
        let mut old = 0u32;
        // SAFETY: `bytes.len() <= len`, exclusive until returned.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len());
            if VirtualProtect(ptr, len, PAGE_EXECUTE_READ, &raw mut old) == 0 {
                return Err("failed to protect executable memory".into());
            }
            let _ = FlushInstructionCache(GetCurrentProcess(), ptr, bytes.len());
        }
        self.chunks.push((base, len));
        Ok(base.cast_const())
    }
}

// ---------------------------------------------------------------------------
// Calling-convention emitters
// ---------------------------------------------------------------------------

#[cfg(all(target_arch = "x86_64", not(windows)))]
fn emit(sig: &Sig) -> Result<Vec<u8>, String> {
    x86_64::emit_sysv(sig)
}

#[cfg(all(target_arch = "x86_64", windows))]
fn emit(sig: &Sig) -> Result<Vec<u8>, String> {
    x86_64::emit_win64(sig)
}

#[cfg(target_arch = "aarch64")]
fn emit(sig: &Sig) -> Result<Vec<u8>, String> {
    aarch64::emit(sig)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn emit(_sig: &Sig) -> Result<Vec<u8>, String> {
    Err("no C call trampolines on this host architecture".into())
}

#[cfg(target_arch = "x86_64")]
#[allow(
    clippy::cast_possible_truncation,
    reason = "register indices and masked fields fit in u8/i32"
)]
mod x86_64 {
    use super::{CType, Sig};

    const RAX: u8 = 0;
    const RCX: u8 = 1;
    const RDX: u8 = 2;
    const RSP: u8 = 4;
    const RSI: u8 = 6;
    const RDI: u8 = 7;
    const R8: u8 = 8;
    const R9: u8 = 9;
    const R10: u8 = 10;
    const R11: u8 = 11;

    fn rex(w: bool, r: u8, b: u8) -> u8 {
        0x40 | (u8::from(w) << 3) | ((r >> 3) << 2) | (b >> 3)
    }

    fn emit_modrm_r11(out: &mut Vec<u8>, reg: u8, disp: i32) {
        let reg = (reg & 7) << 3;
        if disp == 0 {
            out.push(reg | 3);
        } else if let Ok(d8) = i8::try_from(disp) {
            out.push(0x40 | reg | 3);
            out.push(d8.cast_unsigned());
        } else {
            out.push(0x80 | reg | 3);
            out.extend_from_slice(&disp.to_le_bytes());
        }
    }

    fn emit_store_rsp_rax(out: &mut Vec<u8>, disp: i32) {
        out.push(0x48);
        out.push(0x89);
        if disp == 0 {
            out.push(0x04);
            out.push(0x24);
        } else if let Ok(d8) = i8::try_from(disp) {
            out.push(0x44);
            out.push(0x24);
            out.push(d8.cast_unsigned());
        } else {
            out.push(0x84);
            out.push(0x24);
            out.extend_from_slice(&disp.to_le_bytes());
        }
    }

    fn emit_load_gpr(out: &mut Vec<u8>, dst: u8, ty: CType, disp: i32) {
        match ty {
            CType::I8 => {
                out.extend_from_slice(&[rex(true, dst, R11), 0x0F, 0xBE]);
                emit_modrm_r11(out, dst, disp);
            }
            CType::U8 | CType::Bool => {
                out.extend_from_slice(&[rex(false, dst, R11), 0x0F, 0xB6]);
                emit_modrm_r11(out, dst, disp);
            }
            CType::I16 => {
                out.extend_from_slice(&[rex(true, dst, R11), 0x0F, 0xBF]);
                emit_modrm_r11(out, dst, disp);
            }
            CType::U16 => {
                out.extend_from_slice(&[rex(false, dst, R11), 0x0F, 0xB7]);
                emit_modrm_r11(out, dst, disp);
            }
            CType::I32 | CType::U32 | CType::F32 => {
                out.extend_from_slice(&[rex(false, dst, R11), 0x8B]);
                emit_modrm_r11(out, dst, disp);
            }
            CType::I64 | CType::U64 | CType::Ptr | CType::F64 => {
                out.extend_from_slice(&[rex(true, dst, R11), 0x8B]);
                emit_modrm_r11(out, dst, disp);
            }
        }
    }

    fn emit_load_xmm(out: &mut Vec<u8>, xmm: u8, ty: CType, disp: i32) {
        let prefix = match ty {
            CType::F32 => 0xF3,
            CType::F64 => 0xF2,
            _ => unreachable!("ruled out: only floats use xmm"),
        };
        out.extend_from_slice(&[prefix, rex(false, xmm, R11), 0x0F, 0x10]);
        emit_modrm_r11(out, xmm, disp);
    }

    fn emit_sub_rsp(out: &mut Vec<u8>, bytes: i32) {
        if bytes == 0 {
            return;
        }
        if let Ok(b8) = i8::try_from(bytes) {
            out.extend_from_slice(&[0x48, 0x83, 0xEC, b8.cast_unsigned()]);
        } else {
            out.extend_from_slice(&[0x48, 0x81, 0xEC]);
            out.extend_from_slice(&bytes.to_le_bytes());
        }
    }

    fn emit_return_and_epilogue(out: &mut Vec<u8>, result: Option<CType>) {
        // call r10
        out.extend_from_slice(&[0x41, 0xFF, 0xD2]);
        match result {
            None => out.extend_from_slice(&[0x31, 0xC0]), // xor eax, eax
            Some(CType::I8) => out.extend_from_slice(&[0x48, 0x0F, 0xBE, 0xC0]),
            Some(CType::U8 | CType::Bool) => out.extend_from_slice(&[0x0F, 0xB6, 0xC0]),
            Some(CType::I16) => out.extend_from_slice(&[0x48, 0x0F, 0xBF, 0xC0]),
            Some(CType::U16) => out.extend_from_slice(&[0x0F, 0xB7, 0xC0]),
            Some(CType::I32) => out.extend_from_slice(&[0x48, 0x63, 0xC0]),
            Some(CType::U32) => out.extend_from_slice(&[0x89, 0xC0]),
            Some(CType::I64 | CType::U64 | CType::Ptr) => {}
            Some(CType::F32) => out.extend_from_slice(&[0x66, 0x0F, 0x7E, 0xC0]),
            Some(CType::F64) => out.extend_from_slice(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]),
        }
        // leave; ret
        out.extend_from_slice(&[0xC9, 0xC3]);
    }

    #[cfg(not(windows))]
    pub fn emit_sysv(sig: &Sig) -> Result<Vec<u8>, String> {
        const GPREGS: [u8; 6] = [RDI, RSI, RDX, RCX, R8, R9];
        let mut out = Vec::with_capacity(64 + sig.params.len() * 12);
        // push rbp; mov rbp, rsp; mov r10, rdi; mov r11, rsi
        out.extend_from_slice(&[0x55, 0x48, 0x89, 0xE5, 0x49, 0x89, 0xFA, 0x49, 0x89, 0xF3]);

        let mut gpr = 0usize;
        let mut xmm = 0usize;
        let mut reg_moves = Vec::new();
        let mut stack_moves = Vec::new();
        for (k, &ty) in sig.params.iter().enumerate() {
            let disp = i32::try_from(k * 8).map_err(|_| "too many arguments".to_string())?;
            match ty {
                CType::F32 | CType::F64 if xmm < 8 => {
                    reg_moves.push((true, xmm as u8, ty, disp));
                    xmm += 1;
                }
                CType::F32 | CType::F64 => {
                    stack_moves.push((ty, disp));
                }
                _ if gpr < GPREGS.len() => {
                    reg_moves.push((false, GPREGS[gpr], ty, disp));
                    gpr += 1;
                }
                _ => {
                    stack_moves.push((ty, disp));
                }
            }
        }
        let frame = i32::try_from((stack_moves.len() * 8).next_multiple_of(16))
            .map_err(|_| "too many arguments".to_string())?;
        emit_sub_rsp(&mut out, frame);

        for (slot, &(ty, disp)) in stack_moves.iter().enumerate() {
            let off = i32::try_from(slot * 8).map_err(|_| "too many arguments".to_string())?;
            emit_load_gpr(&mut out, RAX, ty, disp);
            emit_store_rsp_rax(&mut out, off);
        }
        for &(is_xmm, reg, ty, disp) in &reg_moves {
            if is_xmm {
                emit_load_xmm(&mut out, reg, ty, disp);
            } else {
                emit_load_gpr(&mut out, reg, ty, disp);
            }
        }
        emit_return_and_epilogue(&mut out, sig.result);
        let _ = (RSP, R10);
        Ok(out)
    }

    #[cfg(windows)]
    pub fn emit_win64(sig: &Sig) -> Result<Vec<u8>, String> {
        const GPREGS: [u8; 4] = [RCX, RDX, R8, R9];
        let mut out = Vec::with_capacity(64 + sig.params.len() * 12);
        // push rbp; mov rbp, rsp; mov r10, rcx; mov r11, rdx
        out.extend_from_slice(&[0x55, 0x48, 0x89, 0xE5, 0x49, 0x89, 0xCA, 0x49, 0x89, 0xD3]);

        let stack_args = sig.params.len().saturating_sub(4);
        let frame = i32::try_from((32 + stack_args * 8).next_multiple_of(16))
            .map_err(|_| "too many arguments".to_string())?;
        // Touch every 4 KiB page for frames larger than one Windows guard page.
        let mut left = frame;
        while left > 4096 {
            emit_sub_rsp(&mut out, 4096);
            // test byte ptr [rsp], 0
            out.extend_from_slice(&[0xF6, 0x04, 0x24, 0x00]);
            left -= 4096;
        }
        emit_sub_rsp(&mut out, left);

        for (k, &ty) in sig.params.iter().enumerate().skip(4) {
            let disp = i32::try_from(k * 8).map_err(|_| "too many arguments".to_string())?;
            let off =
                i32::try_from(32 + (k - 4) * 8).map_err(|_| "too many arguments".to_string())?;
            emit_load_gpr(&mut out, RAX, ty, disp);
            emit_store_rsp_rax(&mut out, off);
        }
        for (k, &ty) in sig.params.iter().enumerate().take(4) {
            let disp = i32::try_from(k * 8).map_err(|_| "too many arguments".to_string())?;
            match ty {
                CType::F32 | CType::F64 => emit_load_xmm(&mut out, k as u8, ty, disp),
                _ => emit_load_gpr(&mut out, GPREGS[k], ty, disp),
            }
        }
        emit_return_and_epilogue(&mut out, sig.result);
        let _ = (RSP, RSI, RDI, R10);
        Ok(out)
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(
    clippy::cast_possible_truncation,
    reason = "masked 12/16-bit immediate fields fit in u32"
)]
mod aarch64 {
    use super::{CType, Sig};

    const X9: u32 = 9;
    const X10: u32 = 10;
    const X11: u32 = 11;
    const X12: u32 = 12;
    const SP: u32 = 31;

    fn push(out: &mut Vec<u8>, insn: u32) {
        out.extend_from_slice(&insn.to_le_bytes());
    }

    fn emit_mov_imm64(out: &mut Vec<u8>, rd: u32, val: u64) {
        let mut first = true;
        for hw in 0..4u32 {
            let part = ((val >> (hw * 16)) & 0xFFFF) as u32;
            if part != 0 || (hw == 0 && val == 0) {
                if first {
                    push(out, 0xD280_0000 | (hw << 21) | (part << 5) | rd);
                    first = false;
                } else {
                    push(out, 0xF280_0000 | (hw << 21) | (part << 5) | rd);
                }
            }
        }
    }

    fn emit_sub_sp(out: &mut Vec<u8>, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let lo = bytes & 0xFFF;
        let hi = (bytes >> 12) & 0xFFF;
        if bytes < (1 << 24) {
            if hi != 0 {
                push(out, 0xD140_03FF | ((hi as u32) << 10));
            }
            if lo != 0 {
                push(out, 0xD100_03FF | ((lo as u32) << 10));
            }
        } else {
            emit_mov_imm64(out, X11, bytes as u64);
            // sub sp, sp, x11, uxtx
            push(out, 0xCB20_63FF | (X11 << 16));
        }
    }

    /// Returns `(base_reg, scaled_imm12)` after materializing an out-of-range
    /// offset into `X12` if necessary.
    fn addr(out: &mut Vec<u8>, base: u32, byte_off: usize, shift: u32) -> (u32, u32) {
        let scaled = byte_off >> shift;
        if scaled <= 0xFFF {
            return (base, scaled as u32);
        }
        emit_mov_imm64(out, X12, byte_off as u64);
        if base == SP {
            // add x12, sp, x12, uxtx
            push(out, 0x8B20_63E0 | (X12 << 16) | X12);
        } else {
            // add x12, base, x12
            push(out, 0x8B00_0000 | (X12 << 16) | (base << 5) | X12);
        }
        (X12, 0)
    }

    fn emit_load(out: &mut Vec<u8>, dst: u32, ty: CType, byte_off: usize, fp_reg: bool) {
        let (opc, shift) = match ty {
            CType::I8 => (0x3980_0000u32, 0),
            CType::U8 | CType::Bool => (0x3940_0000, 0),
            CType::I16 => (0x7980_0000, 1),
            CType::U16 => (0x7940_0000, 1),
            CType::I32 | CType::U32 => (0xB940_0000, 2),
            CType::F32 if fp_reg => (0xBD40_0000, 2),
            CType::F32 => (0xB940_0000, 2),
            CType::I64 | CType::U64 | CType::Ptr => (0xF940_0000, 3),
            CType::F64 if fp_reg => (0xFD40_0000, 3),
            CType::F64 => (0xF940_0000, 3),
        };
        let (base, imm12) = addr(out, X10, byte_off, shift);
        push(out, opc | (imm12 << 10) | (base << 5) | dst);
    }

    fn emit_store_sp(out: &mut Vec<u8>, ty: CType, stack_off: usize) {
        #[cfg(target_os = "macos")]
        let (opc, shift) = match ty {
            CType::I8 | CType::U8 | CType::Bool => (0x3900_0000u32, 0),
            CType::I16 | CType::U16 => (0x7900_0000, 1),
            CType::I32 | CType::U32 | CType::F32 => (0xB900_0000, 2),
            CType::I64 | CType::U64 | CType::Ptr | CType::F64 => (0xF900_0000, 3),
        };
        #[cfg(not(target_os = "macos"))]
        let (opc, shift) = {
            let _ = ty;
            (0xF900_0000u32, 3)
        };
        let (base, imm12) = addr(out, SP, stack_off, shift);
        push(out, opc | (imm12 << 10) | (base << 5) | X11);
    }

    fn stack_slot(ty: CType) -> (usize, usize) {
        #[cfg(target_os = "macos")]
        {
            match ty {
                CType::I8 | CType::U8 | CType::Bool => (1, 1),
                CType::I16 | CType::U16 => (2, 2),
                CType::I32 | CType::U32 | CType::F32 => (4, 4),
                CType::I64 | CType::U64 | CType::Ptr | CType::F64 => (8, 8),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = ty;
            (8, 8)
        }
    }

    pub fn emit(sig: &Sig) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(64 + sig.params.len() * 12);
        // stp x29, x30, [sp, #-16]!
        push(&mut out, 0xA9BF_7BFD);
        // mov x29, sp
        push(&mut out, 0x9100_03FD);
        // mov x9, x0 (slot); mov x10, x1 (args)
        push(&mut out, 0xAA00_03E0 | X9);
        push(&mut out, 0xAA01_03E0 | X10);

        let mut gpr = 0u32;
        let mut fpr = 0u32;
        let mut stack_off = 0usize;
        let mut reg_moves = Vec::new();
        let mut stack_moves = Vec::new();

        for (k, &ty) in sig.params.iter().enumerate() {
            let byte_off = k
                .checked_mul(8)
                .ok_or_else(|| "too many arguments".to_string())?;
            match ty {
                CType::F32 | CType::F64 if fpr < 8 => {
                    reg_moves.push((true, fpr, ty, byte_off));
                    fpr += 1;
                }
                CType::F32 | CType::F64 => {
                    let (size, align) = stack_slot(ty);
                    stack_off = stack_off.next_multiple_of(align);
                    stack_moves.push((ty, byte_off, stack_off));
                    stack_off += size;
                }
                _ if gpr < 8 => {
                    reg_moves.push((false, gpr, ty, byte_off));
                    gpr += 1;
                }
                _ => {
                    let (size, align) = stack_slot(ty);
                    stack_off = stack_off.next_multiple_of(align);
                    stack_moves.push((ty, byte_off, stack_off));
                    stack_off += size;
                }
            }
        }

        let frame = stack_off.next_multiple_of(16);
        emit_sub_sp(&mut out, frame);

        for &(ty, byte_off, off) in &stack_moves {
            emit_load(&mut out, X11, ty, byte_off, false);
            emit_store_sp(&mut out, ty, off);
        }
        for &(is_fp, reg, ty, byte_off) in &reg_moves {
            emit_load(&mut out, reg, ty, byte_off, is_fp);
        }

        // blr x9
        push(&mut out, 0xD63F_0000 | (X9 << 5));

        // Convert result into x0 (u64).
        match sig.result {
            None => push(&mut out, 0xD280_0000),            // mov x0, #0
            Some(CType::I8) => push(&mut out, 0x9340_1C00), // sxtb x0, w0
            Some(CType::U8 | CType::Bool) => push(&mut out, 0x9240_1C00), // and x0, x0, #0xff
            Some(CType::I16) => push(&mut out, 0x9340_3C00), // sxth x0, w0
            Some(CType::U16) => push(&mut out, 0x9240_3C00), // and x0, x0, #0xffff
            Some(CType::I32) => push(&mut out, 0x9340_7C00), // sxtw x0, w0
            Some(CType::U32) => push(&mut out, 0x2A00_03E0), // mov w0, w0
            Some(CType::I64 | CType::U64 | CType::Ptr) => {}
            Some(CType::F32) => push(&mut out, 0x1E26_0000), // fmov w0, s0
            Some(CType::F64) => push(&mut out, 0x9E66_0000), // fmov x0, d0
        }

        // mov sp, x29; ldp x29, x30, [sp], #16; ret
        push(&mut out, 0x9100_03BF);
        push(&mut out, 0xA8C1_7BFD);
        push(&mut out, 0xD65F_03C0);
        Ok(out)
    }
}
