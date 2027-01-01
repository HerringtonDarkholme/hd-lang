//! Host-only formatting of the checked collector's descriptor counters.
use std::borrow::Cow;
use std::cell::UnsafeCell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::host::Host;
use hd_engine::{Instance, Store, Val};

/// Each descriptor: its number, and the kind of what it frees.
#[derive(Clone, Debug)]
pub struct Report(Vec<(u32, u8)>);

/// The `usize` that the export `name` answers: an `i32` on Wasm32, an `i64`
/// on Wasm64.
fn exported(instance: Instance, store: &mut Store<Host>, name: &str) -> Option<usize> {
    let mut answer = [Val::I32(0)];
    instance
        .get_func(&mut *store, name)?
        .call(&mut *store, &[], &mut answer)
        .ok()?;
    match answer[0] {
        Val::I32(n) => usize::try_from(n.cast_unsigned()).ok(),
        Val::I64(n) => usize::try_from(n.cast_unsigned()).ok(),
        _ => None,
    }
}

/// The bytes of the `u64` counters, whose address and number two exports
/// answer. In native-pointer mode (`GuestMemory::Native`), reads directly from
/// the 64-bit pointer `start`; in linear mode, reads from `workers.heap` or
/// `hd.heap`.
fn counters(instance: Instance, store: &mut Store<Host>) -> Option<Cow<'_, [u8]>> {
    let start = exported(instance, store, "hd.cycles.pointer")?;
    let bytes = exported(instance, store, "hd.cycles.length")?.checked_mul(8)?;
    if store.data().is_native_memory() {
        return crate::host::read_native_bytes(start, bytes, store.data().is_multithreaded())
            .ok()
            .map(Cow::Owned);
    }
    let place = start..start.checked_add(bytes)?;
    if let Some(heap) = &store.data().workers.heap {
        return Some(Cow::Owned(shared(heap.data().get(place)?)));
    }
    let heap = instance.get_memory(&mut *store, "hd.heap")?;
    heap.data(&*store).get(place).map(Cow::Borrowed)
}

/// A copy of `bytes` of a heap that other threads may be writing.
#[allow(unsafe_code)]
fn shared(bytes: &[UnsafeCell<u8>]) -> Vec<u8> {
    let read = |byte: &UnsafeCell<u8>| {
        // SAFETY: the pointer is valid for as long as `byte` is borrowed, a
        // `u8` has no alignment to keep, and this side only loads.
        unsafe { AtomicU8::from_ptr(byte.get()) }.load(Ordering::Relaxed)
    };
    bytes.iter().map(read).collect()
}

impl Report {
    #[must_use]
    pub fn read(wasm: &[u8]) -> Option<Self> {
        const NAME: &str = "hd.cycles";
        let sections = hd_run::sections_of(wasm, &[], &[NAME]).ok()?;
        // Its name, after one byte that says how long it is.
        let [(_, section)] = sections[..] else {
            return None;
        };
        Self::decode(section.get(1 + NAME.len()..)?)
    }

    #[must_use]
    pub fn decode(data: &[u8]) -> Option<Self> {
        let (&version, data) = data.split_first()?;
        if version != 1 || !data.len().is_multiple_of(5) {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut entries = Vec::new();
        for row in data.as_chunks::<5>().0 {
            let id = u32::from_le_bytes(row[..4].try_into().ok()?);
            let kind = row[4];
            if id == 0 || kind > 6 || !seen.insert(id) {
                return None;
            }
            entries.push((id, kind));
        }
        Some(Self(entries))
    }

    pub(crate) fn summary(&self, instance: Instance, store: &mut Store<Host>) -> Option<String> {
        let counts = counters(instance, store)?;
        self.format(&counts)
    }

    #[must_use]
    pub fn format(&self, counts: &[u8]) -> Option<String> {
        let mut totals = [0u64; 7];
        for &(id, kind) in &self.0 {
            let at = id as usize * 8;
            if at >= counts.len() {
                continue;
            }
            let count = u64::from_le_bytes(counts.get(at..at + 8)?.try_into().ok()?);
            totals[kind as usize] = totals[kind as usize].checked_add(count)?;
        }
        Some(format!(
            "cycles freed: {} closure envs, {} local cells, {} frames, {} waker/all nodes, {} list/map buffers, {} list/map headers, {} objects\n",
            totals[1], totals[2], totals[3], totals[4], totals[5], totals[6], totals[0]
        ))
    }
}
