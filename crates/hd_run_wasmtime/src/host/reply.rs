use wasmtime::{Caller, Val, ValType};

use super::Host;
use super::Stop;
use crate::codec::{Enc, Wire, encode};

/// Collects due handles without writing the guest's exchange buffer.
/// Output readiness is delivered by the ordered writer, so collecting
/// completions never writes to a potentially full pipe on this thread.
pub fn complete(
    caller: &mut impl wasmtime::AsContextMut<Data = Host>,
) -> wasmtime::Result<Vec<u32>> {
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
    caller: &mut impl wasmtime::AsContextMut<Data = Host>,
    handles: &[u32],
) -> wasmtime::Result<i32> {
    let (count, bytes) = encode_batch(handles)?;
    if !handles.is_empty() {
        put_bytes(caller, &bytes)?;
    }
    Ok(count)
}

pub(crate) fn encode_batch(handles: &[u32]) -> wasmtime::Result<(i32, Vec<u8>)> {
    let count = i32::try_from(handles.len())
        .map_err(|_| Stop::Contract("the wake batch exceeds the i32 count range".into()))?;
    let bytes = handles
        .iter()
        .flat_map(|handle| handle.to_le_bytes())
        .collect();
    Ok((count, bytes))
}

/// Writes `bytes` at offset 0 of the exchange buffer, growing it to fit.
pub(crate) fn put_bytes(
    caller: &mut impl wasmtime::AsContextMut<Data = Host>,
    bytes: &[u8],
) -> wasmtime::Result<i64> {
    let mut cx = caller.as_context_mut();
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

/// The `length` bytes of the guest heap at `address`, or `None` past its
/// end. A program that starts threads has a shared heap.
pub fn heap_bytes(
    store: impl wasmtime::AsContext,
    heap: Option<&wasmtime::Extern>,
    address: u32,
    length: u32,
) -> Option<Vec<u8>> {
    let start = usize::try_from(address).ok()?;
    let end = start.checked_add(usize::try_from(length).ok()?)?;
    match heap? {
        wasmtime::Extern::Memory(memory) => memory.data(&store).get(start..end).map(<[u8]>::to_vec),
        wasmtime::Extern::SharedMemory(memory) => shared_heap_bytes(memory, start, end),
        _ => None,
    }
}

/// A copy of the bytes `start..end` of the shared heap `memory`, or `None`
/// past its end. The test runner reads a case's draw buffer through it
/// (`std-testing.runner.buffer`). Cost: one load per byte; a buffer is at
/// most 16 KiB (`draw_bytes` in lib/std/testing.hd).
#[allow(unsafe_code)]
fn shared_heap_bytes(memory: &wasmtime::SharedMemory, start: usize, end: usize) -> Option<Vec<u8>> {
    let cells = memory.data().get(start..end)?;
    Some(
        cells
            .iter()
            .map(|cell| {
                // SAFETY: `cell` is a byte of the heap, which stays mapped
                // while `memory` lives, and `AtomicU8` has `u8`'s size and
                // alignment. A relaxed atomic load is the access Wasmtime
                // documents for `SharedMemory::data`, so the copy is sound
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

/// The exchange buffer's first `len` bytes: a host call's argument. Its
/// length crosses as a wasm32 `usize` ([`usize_arg`]).
pub(crate) fn bytes(caller: &mut Caller<'_, Host>, len: usize) -> wasmtime::Result<Vec<u8>> {
    let Some(memory) = caller.data().memory else {
        return Err(Stop::Contract("the module has no exchange buffer".into()).into());
    };
    let data = memory.data(&*caller);
    data.get(..len).map(<[u8]>::to_vec).ok_or_else(|| {
        Stop::Contract("an argument length is past the exchange buffer".into()).into()
    })
}

pub(crate) fn text(caller: &mut Caller<'_, Host>, len: usize) -> wasmtime::Result<String> {
    Ok(String::from_utf8_lossy(&bytes(caller, len)?).into_owned())
}

/// An import reply before the one dispatch-side exchange-buffer write.
pub(crate) struct Ret {
    pub(crate) value: Value,
    pub(crate) payload: Option<Vec<u8>>,
    /// An unpublished resource, cleaned if dispatch cannot deliver its reply.
    /// Boxed so ordinary scalar replies grow by only one pointer.
    pub(crate) directory: Option<Box<crate::fs::temp::Directory>>,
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
    pub(crate) fn ready(encoded: Enc) -> wasmtime::Result<Self> {
        let bytes = encoded.into_bytes();
        let length = result_len(i64::try_from(bytes.len()).unwrap_or(i64::MAX))?;
        Ok(Self {
            value: Value::Pair(0, length),
            payload: Some(bytes),
            directory: None,
            server: None,
        })
    }
    pub(crate) fn temporary(directory: crate::fs::temp::Directory) -> wasmtime::Result<Self> {
        let path = crate::abi::Path(directory.path.to_string_lossy().into_owned());
        let mut reply = Self::ready(crate::fs::api::ok(path))?;
        reply.directory = Some(Box::new(directory));
        Ok(reply)
    }
    pub(crate) fn batch(handles: &[u32]) -> wasmtime::Result<Self> {
        let (count, bytes) = encode_batch(handles)?;
        Ok(Self {
            value: Value::Int(i64::from(count)),
            payload: (!handles.is_empty()).then_some(bytes),
            directory: None,
            server: None,
        })
    }
}

/// Argument `i`, a signed integer: an `i64`, or an `i32` whose sign means
/// something (`fact`'s -1). An address, a length, a count or a handle is
/// unsigned and reads with [`usize_arg`].
pub(crate) fn int_arg(params: &[Val], i: usize) -> wasmtime::Result<i64> {
    match params.get(i) {
        Some(Val::I32(v)) => Ok(i64::from(*v)),
        Some(Val::I64(v)) => Ok(*v),
        _ => Err(Stop::Contract(format!("argument {i} is not an integer")).into()),
    }
}

/// Argument `i`, a wasm32 `usize` (an address, a length or a count), which
/// crosses as an `i32`: its bits are the value, past 2 GiB too. Every host
/// import reads one through this.
pub(crate) fn usize_arg(params: &[Val], i: usize) -> wasmtime::Result<usize> {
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
pub(crate) fn int_val(ty: &ValType, v: i64) -> Val {
    match ty {
        ValType::I64 => Val::I64(v),
        // A narrower result keeps its low bits, as a JS number crossing to
        // an `i32` does.
        _ => Val::I32(i32::from_le_bytes(
            v.to_le_bytes()[..4].try_into().unwrap_or([0; 4]),
        )),
    }
}

fn result_len(len: i64) -> wasmtime::Result<i32> {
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
