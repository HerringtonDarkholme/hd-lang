use hd_engine::{Caller, Val, ValType};

use super::Stop;
use super::state::{GuestMemory, Host};
use crate::codec::{Enc, Wire, encode};

/// Collects due handles without writing the guest's exchange buffer.
/// Output readiness is delivered by the ordered writer, so collecting
/// completions never writes to a potentially full pipe on this thread.
pub fn complete(
    caller: &mut impl hd_engine::AsContextMut<Data = Host>,
) -> hd_engine::Result<Vec<u32>> {
    let mut cx = caller.as_context_mut();
    let host = cx.data_mut();
    host.check_deadline()?;
    let due = host.reactor.due();
    host.flush_over_bound();
    Ok(due
        .into_iter()
        .map(|handle| u32::from_le_bytes(handle.to_le_bytes()))
        .collect())
}

/// Delivers precisely the supplied batch, shared by driver wake and block.
/// Collection must not preload memory: an embedding may supply a recorded
/// batch without polling live providers, or overwrite the buffer meanwhile.
pub(crate) fn deliver_batch(
    caller: &mut impl hd_engine::AsContextMut<Data = Host>,
    handles: &[u32],
) -> hd_engine::Result<i32> {
    let (count, bytes) = encode_batch(handles)?;
    if !handles.is_empty() {
        put_bytes(caller, &bytes)?;
    }
    Ok(count)
}

pub(crate) fn encode_batch(handles: &[u32]) -> hd_engine::Result<(i32, Vec<u8>)> {
    let count = i32::try_from(handles.len())
        .map_err(|_| Stop::Contract("the wake batch exceeds the i32 count range".into()))?;
    let bytes = handles
        .iter()
        .flat_map(|handle| handle.to_le_bytes())
        .collect();
    Ok((count, bytes))
}

/// Writes `bytes` for the guest to read.
///
/// - In [`GuestMemory::Linear`] mode: writes at offset 0 of `hd.x`, growing
///   the Wasm memory in 64 KiB pages to fit.
/// - In [`GuestMemory::Native`] mode: writes into `Host::reply_buf` and
///   publishes `(ptr, len)` to the instance's compact [`hd_engine::VmCtx`]
///   (`REPLY_PTR` / `REPLY_LEN`), with zero `hd.x` page growth or cap.
///
/// Cost: O(bytes.len()).
pub fn put_bytes(
    caller: &mut impl hd_engine::AsContextMut<Data = Host>,
    bytes: &[u8],
) -> hd_engine::Result<i64> {
    let mut cx = caller.as_context_mut();
    match cx.data().guest_memory {
        GuestMemory::Native(instance) => {
            let host = cx.data_mut();
            host.reply_buf.clear();
            host.reply_buf.extend_from_slice(bytes);
            let ptr = host.reply_buf.as_mut_ptr();
            let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            instance
                .set_reply(&mut cx, ptr, len)
                .map_err(|e| Stop::Internal(format!("failed to publish native reply: {e}")))?;
            Ok(i64::try_from(bytes.len()).unwrap_or(i64::MAX))
        }
        GuestMemory::Linear => {
            let Some(memory) = cx.data().memory else {
                return Err(Stop::Contract("the module has no exchange buffer".into()).into());
            };
            let size = memory.data_size(&cx);
            if bytes.len() > size {
                let pages = (bytes.len() - size).div_ceil(65536) as u64;
                if memory.grow(&mut cx, pages).is_err() {
                    return Err(Stop::HeapExhausted.into());
                }
            }
            memory.data_mut(&mut cx)[..bytes.len()].copy_from_slice(bytes);
            Ok(i64::try_from(bytes.len()).unwrap_or(i64::MAX))
        }
    }
}

/// Validates a direct 64-bit guest pointer range `(ptr, len)` before reading
/// or writing it: `len == 0` is always valid; otherwise `ptr` must be non-null,
/// `ptr + len` must not overflow, and `len` must fit `isize`.
fn validate_native_range(ptr: usize, len: usize) -> hd_engine::Result<()> {
    if len == 0 {
        return Ok(());
    }
    if ptr == 0 {
        return Err(Stop::Contract(
            "a host call passed a null pointer with non-zero length".into(),
        )
        .into());
    }
    if ptr.checked_add(len).is_none() || isize::try_from(len).is_err() {
        return Err(Stop::Contract(
            "a host call pointer and length overflow the address space".into(),
        )
        .into());
    }
    Ok(())
}

/// Reads `len` bytes directly from a 64-bit guest virtual address `ptr`,
/// using relaxed `AtomicU8` loads when `atomic` is true (multi-threaded
/// native programs) or a single `memcpy` when single-threaded.
///
/// Cost: O(len).
#[allow(unsafe_code)]
pub fn read_native_bytes(ptr: usize, len: usize, atomic: bool) -> hd_engine::Result<Vec<u8>> {
    validate_native_range(ptr, len)?;
    if len == 0 {
        return Ok(Vec::new());
    }
    if atomic {
        let mut out = Vec::with_capacity(len);
        for offset in 0..len {
            // SAFETY: `ptr..ptr + len` is a live guest allocation validated
            // non-null and non-overflowing above; `AtomicU8` has `u8`'s size
            // and 1-byte alignment, and a relaxed atomic load avoids data-race
            // UB beside concurrent guest threads.
            let byte = unsafe {
                std::sync::atomic::AtomicU8::from_ptr((ptr + offset) as *mut u8)
                    .load(std::sync::atomic::Ordering::Relaxed)
            };
            out.push(byte);
        }
        return Ok(out);
    }
    // SAFETY: `ptr..ptr + len` is a live guest allocation validated non-null,
    // non-overflowing, and `<= isize::MAX` above, and no other guest thread is
    // running concurrently (`atomic == false`).
    Ok(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }.to_vec())
}

/// Writes `bytes` directly to a 64-bit guest virtual address `ptr`, using
/// relaxed `AtomicU8` stores when `atomic` is true or a single `memcpy` when
/// single-threaded.
///
/// Cost: O(bytes.len()).
#[allow(unsafe_code)]
pub fn write_native_bytes(ptr: usize, bytes: &[u8], atomic: bool) -> hd_engine::Result<()> {
    validate_native_range(ptr, bytes.len())?;
    if bytes.is_empty() {
        return Ok(());
    }
    if atomic {
        for (offset, &byte) in bytes.iter().enumerate() {
            // SAFETY: `ptr..ptr + bytes.len()` is a live writable guest buffer
            // validated non-null and non-overflowing above; `AtomicU8` has
            // `u8`'s size and 1-byte alignment.
            unsafe {
                std::sync::atomic::AtomicU8::from_ptr((ptr + offset) as *mut u8)
                    .store(byte, std::sync::atomic::Ordering::Relaxed);
            }
        }
        return Ok(());
    }
    // SAFETY: `ptr..ptr + bytes.len()` is a live writable guest buffer
    // validated non-null, non-overflowing, and `<= isize::MAX` above, and no
    // other guest thread is running concurrently (`atomic == false`).
    unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, bytes.len()) }.copy_from_slice(bytes);
    Ok(())
}

/// The `length` bytes of the guest heap at `start` for `store`'s [`Host`]:
/// reads directly from 64-bit pointer `start` in [`GuestMemory::Native`] mode,
/// or from `c_heap` (`Memory` / `SharedMemory`) in [`GuestMemory::Linear`]
/// mode.
pub fn guest_heap_bytes(
    store: impl hd_engine::AsContext<Data = Host>,
    start: usize,
    length: usize,
) -> Option<Vec<u8>> {
    let cx = store.as_context();
    let host = cx.data();
    match host.guest_memory {
        GuestMemory::Native(_) => read_native_bytes(start, length, host.is_multithreaded()).ok(),
        GuestMemory::Linear => heap_bytes(&cx, host.c_heap.as_ref(), start, length),
    }
}

/// The `length` bytes of the guest heap at `start`, or `None` past its
/// end. A program that starts threads has a shared heap.
pub fn heap_bytes(
    store: impl hd_engine::AsContext,
    heap: Option<&hd_engine::Extern>,
    start: usize,
    length: usize,
) -> Option<Vec<u8>> {
    let end = start.checked_add(length)?;
    match heap? {
        hd_engine::Extern::Memory(memory) => {
            memory.data(&store).get(start..end).map(<[u8]>::to_vec)
        }
        hd_engine::Extern::SharedMemory(memory) => shared_heap_bytes(memory, start, end),
        _ => None,
    }
}

/// A copy of the bytes `start..end` of the shared heap `memory`, or `None`
/// past its end. The test runner reads a case's draw buffer through it
/// (`std-testing.runner.buffer`). Cost: one load per byte; a buffer is at
/// most 16 KiB (`draw_bytes` in lib/std/testing.hd).
#[allow(unsafe_code)]
fn shared_heap_bytes(
    memory: &hd_engine::SharedMemory,
    start: usize,
    end: usize,
) -> Option<Vec<u8>> {
    let cells = memory.data().get(start..end)?;
    Some(
        cells
            .iter()
            .map(|cell| {
                // SAFETY: `cell` is a byte of the heap, which stays mapped
                // while `memory` lives, and `AtomicU8` has `u8`'s size and
                // alignment. A relaxed atomic load is the access that the
                // engine documents for `SharedMemory::data`, so the copy is sound
                // even beside a guest store. No guest thread writes the
                // draw buffer meanwhile, so the copy is the case's own: the
                // buffer belongs to the case's `Choices`, which is not
                // `Send`, so only the thread that made it writes it. The
                // runner reads it (1) during that thread's own
                // `Choices.show` host call (`TestExecutionShow`), or
                // (2) once `hd_run::drive` returned before a `show`
                // (`NativeBodyRunner::run_body`): the thread trapped or
                // exited, which drops nothing, so no allocation reuses it.
                unsafe { std::sync::atomic::AtomicU8::from_ptr(cell.get()) }
                    .load(std::sync::atomic::Ordering::Relaxed)
            })
            .collect(),
    )
}

/// Reads a host call's byte-slice argument starting at parameter index `at`.
///
/// - In [`GuestMemory::Linear`] mode: `params[at]` is `len` and the bytes lie
///   at `0..len` in `hd.x`.
/// - In [`GuestMemory::Native`] mode: `params[at]` is a 64-bit guest pointer
///   `ptr` and `params[at + 1]` is `len`; bytes are read directly from
///   `ptr..ptr + len` with zero `hd.x` copy-in.
///
/// Cost: O(len).
pub fn bytes(
    caller: &mut Caller<'_, Host>,
    params: &[Val],
    at: usize,
) -> hd_engine::Result<Vec<u8>> {
    match caller.data().guest_memory {
        GuestMemory::Native(_) => {
            let ptr = usize_arg(params, at)?;
            let len = usize_arg(params, at + 1)?;
            read_native_bytes(ptr, len, caller.data().is_multithreaded())
        }
        GuestMemory::Linear => {
            let len = usize_arg(params, at)?;
            let Some(memory) = caller.data().memory else {
                return Err(Stop::Contract("the module has no exchange buffer".into()).into());
            };
            let data = memory.data(&*caller);
            data.get(..len).map(<[u8]>::to_vec).ok_or_else(|| {
                Stop::Contract("an argument length is past the exchange buffer".into()).into()
            })
        }
    }
}

pub fn text(caller: &mut Caller<'_, Host>, params: &[Val], at: usize) -> hd_engine::Result<String> {
    Ok(String::from_utf8_lossy(&bytes(caller, params, at)?).into_owned())
}

/// An import reply before the one dispatch-side exchange-buffer write.
pub(crate) struct Ret {
    pub(crate) value: Value,
    pub(crate) payload: Option<Vec<u8>>,
    /// An unpublished resource, cleaned if dispatch cannot deliver its reply.
    /// Boxed so ordinary scalar replies grow by only one pointer.
    pub(crate) directory: Option<Box<crate::fs::temp::Directory>>,
    #[cfg(windows)]
    pub(crate) server: Option<Box<crate::server::provider::Publication>>,
}

pub(crate) enum Value {
    Void,
    Int(i64),
    F64(f64),
    Pair(i32, i32),
}

impl Ret {
    pub(crate) fn scalar(value: Value) -> Self {
        Self {
            value,
            payload: None,
            directory: None,
            #[cfg(windows)]
            server: None,
        }
    }
    pub(crate) fn void() -> Self {
        Self::scalar(Value::Void)
    }
    pub(crate) fn int(value: i64) -> Self {
        Self::scalar(Value::Int(value))
    }
    pub(crate) fn pair(status: i32, value: i32) -> Self {
        Self::scalar(Value::Pair(status, value))
    }
    pub(crate) fn bytes(bytes: Vec<u8>) -> Self {
        Self {
            value: Value::Int(i64::try_from(bytes.len()).unwrap_or(i64::MAX)),
            payload: Some(bytes),
            directory: None,
            #[cfg(windows)]
            server: None,
        }
    }
    pub(crate) fn encoded(encoded: Enc) -> Self {
        Self::bytes(encoded.into_bytes())
    }
    /// A structured result: `value`, encoded.
    pub(crate) fn value<T: Wire>(value: &T) -> Self {
        Self::encoded(encode(value))
    }
    pub(crate) fn ready(encoded: Enc) -> hd_engine::Result<Self> {
        Self::ready_bytes(encoded.into_bytes())
    }
    pub(crate) fn ready_bytes(bytes: Vec<u8>) -> hd_engine::Result<Self> {
        let length = result_len(i64::try_from(bytes.len()).unwrap_or(i64::MAX))?;
        Ok(Self {
            value: Value::Pair(0, length),
            payload: Some(bytes),
            directory: None,
            #[cfg(windows)]
            server: None,
        })
    }
    pub(crate) fn temporary(directory: crate::fs::temp::Directory) -> hd_engine::Result<Self> {
        let path = crate::abi::Path(directory.path.to_string_lossy().into_owned());
        let mut reply = Self::ready(crate::fs::api::ok(path))?;
        reply.directory = Some(Box::new(directory));
        Ok(reply)
    }
    pub(crate) fn batch(handles: &[u32]) -> hd_engine::Result<Self> {
        let (count, bytes) = encode_batch(handles)?;
        Ok(Self {
            value: Value::Int(i64::from(count)),
            payload: (!handles.is_empty()).then_some(bytes),
            directory: None,
            #[cfg(windows)]
            server: None,
        })
    }
}

/// Argument `i`, a signed integer: an `i64`, or an `i32` whose sign means
/// something (`fact`'s -1). An address, a length, a count or a handle is
/// unsigned and reads with [`usize_arg`].
pub(crate) fn int_arg(params: &[Val], i: usize) -> hd_engine::Result<i64> {
    match params.get(i) {
        Some(Val::I32(v)) => Ok(i64::from(*v)),
        Some(Val::I64(v)) => Ok(*v),
        _ => Err(Stop::Contract(format!("argument {i} is not an integer")).into()),
    }
}

/// Argument `i`, a wasm32 `usize` (an address, a length or a count), which
/// crosses as an `i32`: its bits are the value, past 2 GiB too. Every host
/// import reads one through this.
pub(crate) fn usize_arg(params: &[Val], i: usize) -> hd_engine::Result<usize> {
    match params.get(i) {
        Some(Val::I32(v)) => usize::try_from(v.cast_unsigned())
            .map_err(|_| Stop::Contract(format!("argument {i} does not fit a usize")).into()),
        // A Wasm64 address (`types.usize.targets`).
        Some(Val::I64(v)) => usize::try_from(v.cast_unsigned())
            .map_err(|_| Stop::Contract(format!("argument {i} does not fit a usize")).into()),
        _ => Err(Stop::Contract(format!("argument {i} is not a usize")).into()),
    }
}

/// The value of result type `ty` for the integer `v`.
pub(crate) fn int_val(ty: ValType, v: i64) -> Val {
    match ty {
        ValType::I64 => Val::I64(v),
        // A narrower result keeps its low bits, as a JS number crossing to
        // an `i32` does.
        _ => Val::I32(i32::from_le_bytes(
            v.to_le_bytes()[..4].try_into().unwrap_or([0; 4]),
        )),
    }
}

fn result_len(len: i64) -> hd_engine::Result<i32> {
    i32::try_from(len).map_err(|_| Stop::HeapExhausted.into())
}

/// A handle argument; one that no `i32` holds names no operation.
pub(crate) fn handle(h: i64) -> i32 {
    i32::try_from(h).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wasm32 address past 2 GiB arrives as a negative `i32`; its bits
    /// are the address, which `int_arg` would have sign-extended.
    #[test]
    fn an_address_past_two_gib_reads_unsigned() {
        let address: u32 = 0x81CC_A418;
        let params = [Val::I32(address.cast_signed())];
        assert_eq!(usize_arg(&params, 0).ok(), usize::try_from(address).ok());
        assert!(int_arg(&params, 0).is_ok_and(|v| v < 0));
    }
}
