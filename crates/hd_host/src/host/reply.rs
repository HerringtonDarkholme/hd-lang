use hd_engine::{Caller, Val, ValType};

use super::Stop;
use super::shared_copy;
use super::state::Host;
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
/// They are in `Host::reply_buf`, and the instance's compact [`hd_engine::VmCtx`]
/// says where (`REPLY_PTR`, `REPLY_LEN`).
///
/// Cost: O(bytes.len()).
pub fn put_bytes(
    caller: &mut impl hd_engine::AsContextMut<Data = Host>,
    bytes: &[u8],
) -> hd_engine::Result<i64> {
    let mut cx = caller.as_context_mut();
    let Some(instance) = cx.data().instance() else {
        return Err(Stop::Contract("a reply before the program has an instance".into()).into());
    };
    let host = cx.data_mut();
    host.reply_buf.clear();
    host.reply_buf.extend_from_slice(bytes);
    let ptr = host.reply_buf.as_mut_ptr();
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    instance.set_reply(&mut cx, ptr, len);
    Ok(i64::try_from(bytes.len()).unwrap_or(i64::MAX))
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
/// by relaxed atomic loads when `atomic` is true (multi-threaded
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
        // SAFETY: `ptr..ptr + len` is a live guest allocation validated non-null and
        // non-overflowing above, which the guest's threads alone use meanwhile.
        return Ok(unsafe { shared_copy::load(ptr as *const u8, len) });
    }
    // SAFETY: `ptr..ptr + len` is a live guest allocation validated non-null,
    // non-overflowing, and `<= isize::MAX` above, and no other guest thread is
    // running concurrently (`atomic == false`).
    Ok(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }.to_vec())
}

/// Writes `bytes` directly to a 64-bit guest virtual address `ptr`, using
/// relaxed atomic stores when `atomic` is true or a single `memcpy` when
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
        // SAFETY: `ptr..ptr + bytes.len()` is a live writable guest buffer validated
        // non-null and non-overflowing above, which the guest's threads alone use meanwhile.
        unsafe { shared_copy::store(ptr as *mut u8, bytes) };
        return Ok(());
    }
    // SAFETY: `ptr..ptr + bytes.len()` is a live writable guest buffer
    // validated non-null, non-overflowing, and `<= isize::MAX` above, and no
    // other guest thread is running concurrently (`atomic == false`).
    unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, bytes.len()) }.copy_from_slice(bytes);
    Ok(())
}

/// The `length` bytes at the address `start` of the memory of `store`'s program, or
/// `None` for an address that is none.
pub fn guest_heap_bytes(
    store: impl hd_engine::AsContext<Data = Host>,
    start: usize,
    length: usize,
) -> Option<Vec<u8>> {
    read_native_bytes(start, length, store.as_context().data().is_multithreaded()).ok()
}

/// A host call's byte-slice argument: `params[at]` is its address, and
/// `params[at + 1]` its length.
///
/// Cost: O(len).
pub fn bytes(
    caller: &mut Caller<'_, Host>,
    params: &[Val],
    at: usize,
) -> hd_engine::Result<Vec<u8>> {
    let ptr = usize_arg(params, at)?;
    let len = usize_arg(params, at + 1)?;
    read_native_bytes(ptr, len, caller.data().is_multithreaded())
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
    pub(crate) directory: Option<crate::Only<Box<crate::fs::temp::Directory>>>,
    #[cfg(windows)]
    pub(crate) server: Option<Box<crate::server::provider::Publication>>,
}

pub(crate) enum Value {
    Void,
    Int(i64),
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
        reply.directory = crate::only(Box::new(directory));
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

/// Argument `i`, a `usize` (an address, a length or a count), or a count that
/// crosses as an `i32`: its bits are the value. Every host import reads one
/// through this.
pub(crate) fn usize_arg(params: &[Val], i: usize) -> hd_engine::Result<usize> {
    match params.get(i) {
        Some(Val::I32(v)) => usize::try_from(v.cast_unsigned())
            .map_err(|_| Stop::Contract(format!("argument {i} does not fit a usize")).into()),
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

    /// A count past 2 GiB in an `i32` is negative there; its bits are the
    /// count, which `int_arg` would have sign-extended.
    #[test]
    fn a_count_past_two_gib_reads_unsigned() {
        let count: u32 = 0x81CC_A418;
        let params = [Val::I32(count.cast_signed())];
        assert_eq!(usize_arg(&params, 0).ok(), usize::try_from(count).ok());
        assert!(int_arg(&params, 0).is_ok_and(|v| v < 0));
    }
}
