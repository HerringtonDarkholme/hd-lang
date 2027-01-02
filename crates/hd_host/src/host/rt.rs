//! The runtime imports, which no host trait owns: `hd:rt`'s `block`,
//! `abort`, `stderr`, `stdout`, `panic`, `fact`, `hash_seed`,
//! `thread_spawn` and `thread_watch`, and the `hd:prim` primitives: case
//! mapping and the snapshot update hook.

use hd_engine::{Caller, Val};

use super::kind::{Prim, Rt};
use super::link::deadlock;
use super::reply::{Ret, complete, handle, int_arg, text, usize_arg};
use super::{Host, Stop};

/// The method of a task's wait for a thread among the reactor's native
/// calls: no package interface has this index.
const WATCH: (usize, usize) = (usize::MAX, 0);

/// An `hd:rt` import.
pub(super) fn rt(
    import: Rt,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    Ok(match import {
        Rt::Stderr => {
            let t = text(caller, params, 0)?;
            caller.data_mut().guest_err(&t);
            Ret::void()
        }
        Rt::Panic => {
            caller.data_mut().begin_panic();
            Ret::void()
        }
        // A facts body starts, with its label in the buffer (or `(ptr, len)` in
        // native-pointer mode), or ends (-1).
        Rt::Fact => {
            // The sentinel is a signed -1; a label's length is unsigned.
            let len_at = usize::from(caller.data().is_native_memory());
            if int_arg(params, len_at)? == -1 {
                caller.data_mut().facts.pop();
            } else {
                let label = text(caller, params, 0)?;
                caller.data_mut().facts.push(label);
            }
            Ret::void()
        }
        // Held with `Console`'s output, so a later `stderr` write puts it
        // first.
        Rt::Stdout => {
            let t = text(caller, params, 0)?;
            let host = caller.data_mut();
            host.out.extend_from_slice(t.as_bytes());
            host.flush_over_bound();
            Ret::void()
        }
        Rt::Block => loop {
            let handles = complete(caller)?;
            if !handles.is_empty() {
                return Ret::batch(&handles);
            }
            if !caller.data_mut().wait()? {
                return Err(deadlock(caller.data_mut()));
            }
        },
        Rt::Abort => {
            let h = int_arg(params, 0)?;
            caller.data_mut().abort(handle(h));
            Ret::void()
        }
        // No program waits, starts a child or hears of its stop itself on Windows
        // (`Host::ambient`, `Host::scope`).
        #[cfg(not(unix))]
        Rt::Idle | Rt::Child | Rt::Stop => Ret::int(0),
        #[cfg(unix)]
        Rt::Idle => {
            let watch = i32::try_from(int_arg(params, 0)?).unwrap_or(-1);
            Ret::int(caller.data_mut().idle(watch))
        }
        #[cfg(unix)]
        Rt::Child => {
            let process = i32::try_from(int_arg(params, 0)?).unwrap_or(0);
            let runs = int_arg(params, 1)? != 0;
            caller.data_mut().own_child(process, runs)?;
            Ret::void()
        }
        Rt::Names => {
            let name = text(caller, params, 0)?;
            let to = i32::try_from(int_arg(params, 2)?).unwrap_or(-1);
            // No program looks one up itself on Windows (`Host::scope`).
            #[cfg(unix)]
            super::names::look_up(name, to);
            #[cfg(not(unix))]
            let _ = (name, to);
            Ret::void()
        }
        #[cfg(unix)]
        Rt::Served => Ret::int(crate::served::served(caller, params)?),
        // No run serves another's calls: an ordinary one is told so.
        #[cfg(not(unix))]
        Rt::Served => Ret::int(-2),
        #[cfg(unix)]
        Rt::Stop => {
            let to = i32::try_from(int_arg(params, 0)?).unwrap_or(-1);
            caller.data_mut().tell_stop(to)?;
            Ret::void()
        }
        // A read-only host fact, independent of grants or environment.
        Rt::PathIsWindows => Ret::int(i64::from(cfg!(windows))),
        // The run's map hash key: 64 random bits. The instance asks once
        // and keeps it in a runtime global; a session's journal records
        // the call, so a rebuild hashes with the same key.
        // A stage whose work is counted (`EngineConfig::metered`) always gets the
        // same one: the probes of its maps are part of the count.
        Rt::HashSeed if caller.get_fuel().is_ok() => Ret::int(0x5EED),
        Rt::HashSeed => {
            let bytes = crate::sys::random(8)?;
            let mut seed = [0u8; 8];
            seed.copy_from_slice(&bytes);
            Ret::int(i64::from_le_bytes(seed))
        }
        Rt::ThreadSpawn => {
            let block = usize_arg(params, 0)?;
            let host = caller.data();
            let started = if host.is_native_memory() {
                host.workers
                    .threaded
                    .store(true, std::sync::atomic::Ordering::Release);
                host.workers.spawn.as_ref().is_some_and(|spawn| {
                    crate::workers::start_native_thread(
                        spawn,
                        std::sync::Arc::clone(&host.workers.threaded),
                        host.workers.statics.clone(),
                        block,
                        host.workers.ends_with_thread,
                    )
                })
            } else {
                (host.workers.spawn.as_ref())
                    .zip(host.workers.heap.clone())
                    .is_some_and(|(spawn, heap)| {
                        crate::workers::start_thread(
                            spawn,
                            heap,
                            block,
                            host.workers.ends_with_thread,
                        )
                    })
            };
            Ret::int(i64::from(started))
        }
        // A task's wait for a thread's end (`module.rt.thread.running`):
        // always pending, on its waiter thread (`workers::watch` or
        // `workers::watch_native`).
        Rt::ThreadWatch { finish: false } => {
            // `seen` is a word's bits, which an i32 carries as they are.
            let seen = i32::try_from(int_arg(params, 1)?)
                .unwrap_or_default()
                .cast_unsigned();
            let address = usize_arg(params, 0)?;
            let host = caller.data_mut();
            let call = if host.is_native_memory() {
                if address == 0
                    || !address.is_multiple_of(align_of::<std::sync::atomic::AtomicU32>())
                {
                    return Err(Stop::Contract(
                        "a thread's watch address is null or misaligned".into(),
                    )
                    .into());
                }
                #[allow(unsafe_code)]
                // SAFETY: `address` is non-null, 4-byte aligned, and points to
                // a live guest thread block `AtomicU32` owned by the task until
                // the watch completes or its abort returns.
                unsafe { crate::workers::watch_native(address, seen) }
                    .map_err(|e| Stop::Internal(format!("no thread waits for a thread: {e}")))?
            } else {
                let heap = (host.workers.heap.clone())
                    .ok_or_else(|| Stop::Internal("a thread's wait with no shared heap".into()))?;
                let addr = u64::try_from(address).unwrap_or(u64::MAX);
                crate::workers::watch(heap, addr, seen)
                    .map_err(|e| Stop::Internal(format!("no thread waits for a thread: {e}")))?
            };
            let h = (host.reactor.native(call, WATCH))
                .ok_or_else(|| Stop::Internal("a thread's wait ended before it began".into()))?;
            Ret::pair(1, h)
        }
        Rt::ThreadWatch { finish: true } => {
            let h = handle(int_arg(params, 0)?);
            let host = caller.data_mut();
            (host.reactor.finish_native(h, WATCH, &mut host.handles))
                .and_then(Result::ok)
                .ok_or_else(|| {
                    Stop::Contract("a finish of an operation that is not completed".into())
                })?;
            Ret::int(0)
        }
        // A step instance refuses a step (`std-durable.step-do.nested`).
        // A durable run, and a test case under `hd test --durable`, run
        // each step in a step instance (`cli.durable.step`,
        // `cli.test.durable`); any other run runs it in place.
        Rt::StepMode => {
            let host = caller.data();
            let has_test_steps = {
                #[cfg(feature = "compiler")]
                {
                    host.test_steps.is_some()
                }
                #[cfg(not(feature = "compiler"))]
                {
                    false
                }
            };
            Ret::int(if host.in_step {
                2
            } else {
                i64::from(host.durable.is_some() || has_test_steps)
            })
        }
        Rt::Step { finish } => return crate::steps::call(finish, caller, params),
        // ruled out: the heap is a memory, never called (`link.rs`).
        Rt::Heap => return Err(Stop::Internal("the heap is not a function".into()).into()),
    })
}

/// A string that a primitive gives. On OS memory the reply is the string's own
/// bytes, whose length the context says; in the exchange buffer its length is
/// before it.
fn string(host: &Host, value: String) -> Ret {
    if host.is_native_memory() {
        Ret::bytes(value.into_bytes())
    } else {
        Ret::value(&value)
    }
}

/// An `hd:prim` import: answered from its arguments alone.
pub(super) fn prim(
    import: Prim,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    Ok(match import {
        Prim::Lower | Prim::Upper => {
            let t = text(caller, params, 0)?;
            // Unicode Default Case Conversion with full mappings
            // (std-text.string.lower): `ß` gives `SS`, and the final sigma
            // goes by its context.
            let s = if matches!(import, Prim::Lower) {
                t.to_lowercase()
            } else {
                t.to_uppercase()
            };
            string(caller.data(), s)
        }
        Prim::Scope => {
            let key = text(caller, params, 0)?;
            let scope = caller.data().scope(&key);
            string(caller.data(), scope)
        }
        // `std.testing.snapshot`'s hook: the failing call's text, which
        // holds its site, goes to the case's state in an update run.
        Prim::SnapshotUpdate => {
            let t = text(caller, params, 0)?;
            #[cfg(feature = "compiler")]
            let recorded = caller
                .data()
                .testing
                .as_ref()
                .is_some_and(|state| state.record_snapshot(t));
            #[cfg(not(feature = "compiler"))]
            let recorded = {
                let _ = t;
                false
            };
            Ret::int(i64::from(recorded))
        }
    })
}
