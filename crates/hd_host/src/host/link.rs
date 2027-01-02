use hd_base::HashSet;
use hd_base::wire::{Reader, Writer};
use hd_host_abi::messages;

use hd_engine::{
    Caller, DirectImport, FuncType, ImportType, Linker, StoreContextMut, Val, ValType,
};
use hd_run::durable::op;
use hd_run::journal::{self, Recorder, read_handles, tag};

use super::Stop;
use super::boundary::{self, Data, Delivery};
use super::call::call;
use super::kind::{Kind, Record};
use super::reply::{Ret, Value, bytes, int_val};
use super::state::Host;
use crate::profiles::RuntimeProfile;

/// Reports the deadlock, the `suspension-deadlock` panic
/// (`req.entry.deadlock`), and stops the instance.
pub fn deadlock(host: &mut Host) -> hd_engine::Error {
    host.report_panic(messages::DEADLOCK_CATEGORY, messages::DEADLOCK);
    Stop::Deadlock.into()
}

/// The capability key of an import module, `hd:<Key>`.
#[must_use]
pub fn capability(module: &str) -> Option<&str> {
    module.strip_prefix("hd:")
}

/// Validates `ty`'s result count and types against `kind`, returning the
/// stack-allocated result types when valid.
fn result_types(kind: Kind, ty: &FuncType, native_mem: bool) -> Option<[ValType; 2]> {
    let mut rvals = [ValType::I32; 2];
    let mut rlen = 0usize;
    for v in ty.results() {
        if rlen >= rvals.len() {
            return None;
        }
        rvals[rlen] = v;
        rlen += 1;
    }
    kind.takes_results(&rvals[..rlen], native_mem)
        .then_some(rvals)
}

fn unexpected_signature(kind: Kind, site: Option<&Site>) -> hd_engine::Error {
    if let Some(site) = site {
        return Stop::Contract(format!(
            "the import `{}` `{}` has an unexpected signature",
            site.module, site.name
        ))
        .into();
    }
    let (module, name) = kind.import_name();
    Stop::Contract(format!(
        "the import `{module}` `{name}` has an unexpected signature"
    ))
    .into()
}

/// One body of a host import call, shared by direct linking ([`resolve_plain`])
/// and `Linker` definition (`define_with`). Malformed result shapes are refused
/// before any provider effect; when `site` is `Some`, also handles REPL journal
/// recording and replay.
fn dispatch_call(
    kind: Kind,
    results: Option<[ValType; 2]>,
    site: Option<&Site>,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
    out: &mut [Val],
) -> hd_engine::Result<Delivery> {
    let Some(rvals) = results else {
        return Err(unexpected_signature(kind, site));
    };
    let Ret {
        value,
        payload,
        directory,
        #[cfg(windows)]
        server,
    } = if let Some(site) = site {
        let host = caller.data();
        let replaying = host.replay.is_some() && site.record != Record::Skip;
        let args = if site.record == Record::Call && (replaying || host.journal.is_some()) {
            // A recording whose arguments cannot be read records
            // nothing: the call fails at the same read.
            match site.args(caller, params) {
                Ok(args) => Some(args),
                Err(error) if replaying => return Err(error),
                Err(_) => None,
            }
        } else {
            None
        };
        let ret = if replaying {
            site.serve(caller, params, args.as_deref())?
        } else {
            if site.record != Record::Skip {
                caller.data_mut().calls += 1;
            }
            call(kind, caller, params)?
        };
        if let Some(journal) = caller.data_mut().journal.as_mut() {
            let args = args.as_deref().unwrap_or_default();
            site.record(journal, params, args, &ret.value, ret.payload.as_deref());
        }
        ret
    } else {
        if kind.record() != Record::Skip {
            caller.data_mut().calls += 1;
        }
        call(kind, caller, params)?
    };
    match (value, out) {
        (Value::Void, []) => {}
        // Native OS-memory buffer-returning imports deliver the reply via
        // VmCtx (REPLY_PTR, REPLY_LEN) and declare zero Wasm results.
        (Value::Int(_), []) if caller.data().is_native_memory() => {}
        (Value::Int(v), [one]) => *one = int_val(rvals[0], v),
        (Value::F64(v), [one]) => *one = Val::F64(v.to_bits()),
        (Value::Pair(s, v), [a, b]) => {
            *a = int_val(rvals[0], i64::from(s));
            *b = int_val(rvals[1], i64::from(v));
        }
        _ => return Err(unexpected_signature(kind, site)),
    }
    Ok(Delivery {
        payload,
        directory,
        #[cfg(windows)]
        server,
    })
}

/// Resolves a single import for a plain (non-durable, non-session,
/// non-package-hosted) run directly without building `Linker` hash maps,
/// `defined` sets, or `boundary::Site` string allocations.
///
/// cost: O(1) per import, zero hash tables or string clones.
pub(crate) fn resolve_plain(
    ctx: &mut StoreContextMut<'_, Host>,
    import: &ImportType<'_>,
    profile: RuntimeProfile,
    native_mem: bool,
) -> hd_engine::Result<DirectImport<Host>> {
    let (m, n) = (import.module(), import.name());
    let Some(kind) = Kind::with_profile(m, n, profile) else {
        return Err(hd_engine::Error::msg(unsupported_message(m, n)));
    };
    if crate::WHOLE && matches!(kind, Kind::Rt(super::kind::Rt::Heap)) {
        let Some(ty) = import.ty().memory().cloned() else {
            return Err(hd_engine::Error::msg(format!(
                "the import `{m}` `{n}` is not a memory"
            )));
        };
        let heap = crate::engine::ensure_shared_heap(ctx, ty)?;
        return Ok(DirectImport::Extern(heap.into()));
    }
    let Some(ty) = import.ty().func().cloned() else {
        return Err(hd_engine::Error::msg(format!(
            "the import `{m}` `{n}` is not a function"
        )));
    };
    let results = result_types(kind, &ty, native_mem);
    Ok(DirectImport::SyncFunc(
        ty,
        Box::new(move |mut caller, params, out| {
            let delivery = dispatch_call(kind, results, None, &mut caller, params, out)?;
            boundary::deliver(&mut caller, delivery)
        }),
    ))
}

/// Defines each import of `module` in `linker` not already in `defined`,
/// or names the first one that does not run on `native` yet.
pub fn define(
    linker: &mut Linker<Host>,
    module: &hd_engine::Module,
    profile: RuntimeProfile,
    defined: &mut HashSet<(String, String)>,
) -> Result<(), String> {
    define_with(
        linker,
        module.imports(),
        module.is_native_mem(),
        defined,
        |module, name| Kind::with_profile(module, name, profile),
    )
}

/// Defines the host imports of a session input (docs/compiler/live-execution.md) in the
/// linker: every host import not already defined (`defined`).
pub(crate) fn define_session(
    linker: &mut Linker<Host>,
    module: &hd_engine::Module,
    profile: RuntimeProfile,
    defined: &mut HashSet<(String, String)>,
) -> Result<(), String> {
    let host = module.imports();
    define_with(
        linker,
        host,
        module.is_native_mem(),
        defined,
        |module, name| Kind::with_profile(module, name, profile),
    )
}

#[cfg(feature = "compiler")]
pub(crate) fn define_test(
    linker: &mut Linker<Host>,
    module: &hd_engine::Module,
    kind: crate::test_engine::TestHostKind,
) -> Result<(), String> {
    define_with(
        linker,
        module.imports(),
        module.is_native_mem(),
        &mut HashSet::default(),
        |module, name| Kind::with_test(module, name, kind),
    )
}

fn define_with<'m>(
    linker: &mut Linker<Host>,
    imports: impl Iterator<Item = hd_engine::ImportType<'m>>,
    native_mem: bool,
    defined: &mut HashSet<(String, String)>,
    kind_of: impl Fn(&str, &str) -> Option<Kind>,
) -> Result<(), String> {
    for import in imports {
        let (m, n) = (import.module(), import.name());
        // Wasm permits repeated imports. Node reuses the same property;
        // the linker likewise needs only one definition for that name, and
        // a session's linker one for all its inputs.
        let key = (m.to_owned(), n.to_owned());
        if defined.contains(&key) {
            continue;
        }
        let Some(kind) = kind_of(m, n) else {
            return Err(unsupported_message(m, n));
        };
        if matches!(kind, Kind::Rt(super::kind::Rt::Heap)) {
            continue;
        }
        let Some(ty) = import.ty().func().cloned() else {
            return Err(format!("the import `{m}` `{n}` is not a function"));
        };
        let results = result_types(kind, &ty, native_mem);
        let site = Site {
            index: defined.len(),
            record: kind.record(),
            input: kind.input(),
            module: key.0.clone(),
            name: key.1.clone(),
        };
        boundary::define(
            linker,
            defined,
            (m, n),
            FuncType::clone(&ty),
            (kind.form(), Data::Exchange(kind.input())),
            boundary::Parks::Never,
            move |caller, params, out| {
                dispatch_call(kind, results, Some(&site), caller, params, out)
            },
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// One defined import, as a session's journal records its calls and a
/// rebuild's replay serves them: the recorder and the replayer sit here,
/// where every host import is dispatched (docs/compiler/live-execution.md). `index` is
/// unique in its linker.
struct Site {
    index: usize,
    record: Record,
    /// The parameter that holds the length of the exchange buffer bytes
    /// the call reads (`Kind::input`).
    input: Option<usize>,
    module: String,
    name: String,
}

/// The handle a `.finish` or `abort` names; no live one is negative.
fn handle_param(params: &[Val]) -> u32 {
    params
        .first()
        .and_then(|p| match p {
            Val::I32(v) => u32::try_from(*v).ok(),
            Val::I64(v) => u32::try_from(*v).ok(),
            _ => None,
        })
        .unwrap_or(u32::MAX)
}

impl Site {
    /// The call's arguments as a journal holds them: its scalar
    /// parameters, then the exchange buffer bytes it reads.
    ///
    /// In native-pointer mode (`GuestMemory::Native`), the buffer argument
    /// crosses as `(ptr, len)` at `(i, i + 1)`: the non-deterministic ASLR
    /// pointer at `i` is omitted while the deterministic length at `i + 1` is
    /// recorded, matching the linear-memory journal wire format.
    fn args(&self, caller: &mut Caller<'_, Host>, params: &[Val]) -> hd_engine::Result<Vec<u8>> {
        let mut args = Vec::new();
        let skip_ptr = caller
            .data()
            .is_native_memory()
            .then_some(self.input)
            .flatten();
        for (idx, param) in params.iter().enumerate() {
            if skip_ptr == Some(idx) {
                continue;
            }
            match param {
                Val::I32(v) => journal::put_int_arg(&mut args, i64::from(*v)),
                Val::I64(v) => journal::put_int_arg(&mut args, *v),
                Val::F32(bits) => journal::put_float_arg(&mut args, u64::from(*bits)),
                Val::F64(bits) => journal::put_float_arg(&mut args, *bits),
                Val::V128(_) => {}
            }
        }
        if let Some(i) = self.input {
            args.extend(bytes(caller, params, i)?);
        }
        Ok(args)
    }

    /// Answers a call of a replayed input from its record instead of making
    /// it. A call the record does not hold next is a divergence, which
    /// stops the input; the replay keeps its message.
    fn serve(
        &self,
        caller: &mut Caller<'_, Host>,
        params: &[Val],
        args: Option<&[u8]>,
    ) -> hd_engine::Result<Ret> {
        let host = caller.data_mut();
        host.check_deadline()?;
        let replay = host
            .replay
            .as_mut()
            .ok_or_else(|| Stop::Internal("a call served with no replay".into()))?;
        let read_ret = |r: &mut Reader<'_>| -> Result<Ret, String> {
            let value = match r.u8() {
                tag::VAL_VOID => Value::Void,
                tag::VAL_INT => Value::Int(r.u64().cast_signed()),
                tag::VAL_F64 => Value::F64(f64::from_bits(r.u64())),
                tag::VAL_PAIR => Value::Pair(r.u32().cast_signed(), r.u32().cast_signed()),
                other => return Err(format!("the `durable` stage: unknown value tag {other}")),
            };
            let payload = (r.u8() == 1).then(|| r.blob().to_vec());
            Ok(Ret {
                value,
                payload,
                directory: None,
                #[cfg(windows)]
                server: None,
            })
        };
        let served = match self.record {
            Record::Skip => {
                return Err(Stop::Internal("an `hd:prim` call is never served".into()).into());
            }
            Record::Call => replay.step(
                op::SESSION_REPLAY_CALL,
                |w| {
                    w.str(&self.module);
                    w.str(&self.name);
                    w.bytes.extend_from_slice(args.unwrap_or_default());
                },
                read_ret,
            ),
            Record::Finish => replay.step(
                op::SESSION_REPLAY_FINISH,
                |w| w.u32(handle_param(params)),
                read_ret,
            ),
            Record::Abort => replay.step(
                op::SESSION_REPLAY_ABORT,
                |w| w.u32(handle_param(params)),
                |_| Ok(Ret::void()),
            ),
            Record::Block => match replay.step(
                op::SESSION_REPLAY_BLOCK,
                |_| {},
                |r| Ok((r.u8() == 1).then(|| read_handles(r))),
            ) {
                Ok(Some(handles)) => return Ret::batch(&handles),
                // The first run's block found nothing pending either.
                Ok(None) => return Err(deadlock(host)),
                Err(message) => Err(message),
            },
        };
        served.map_err(|_| Stop::Diverged.into())
    }

    /// Writes the row of a call with the arguments `args` that returned
    /// `value` and `payload`.
    fn record(
        &self,
        journal: &mut Recorder,
        params: &[Val],
        args: &[u8],
        value: &Value,
        payload: Option<&[u8]>,
    ) {
        let write_reply = |w: &mut Writer| {
            match *value {
                Value::Void => w.u8(tag::VAL_VOID),
                Value::Int(v) => {
                    w.u8(tag::VAL_INT);
                    w.u64(v.cast_unsigned());
                }
                Value::F64(v) => {
                    w.u8(tag::VAL_F64);
                    w.u64(v.to_bits());
                }
                Value::Pair(status, v) => {
                    w.u8(tag::VAL_PAIR);
                    w.u32(status.cast_unsigned());
                    w.u32(v.cast_unsigned());
                }
            }
            w.u8(u8::from(payload.is_some()));
            if let Some(bytes) = payload {
                w.blob(bytes);
            }
        };
        match self.record {
            Record::Skip => {}
            Record::Call => journal.call(self.index, &self.module, &self.name, args, write_reply),
            Record::Finish => journal.finish(handle_param(params), write_reply),
            Record::Block => {
                let handles: Vec<u32> = payload
                    .unwrap_or_default()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect();
                journal.block(&handles);
            }
            Record::Abort => journal.abort(handle_param(params)),
        }
    }
}

/// The error of an import that does not run on `native` yet.
#[must_use]
pub fn unsupported_message(module: &str, name: &str) -> String {
    match capability(module).filter(|k| crate::abi::Trait::from_key(k).is_some()) {
        Some(key) => format!(
            "the program uses `{key}` (`{module}` `{name}`), which is not yet on `native`; run it with `--engine node`"
        ),
        None => format!("the import `{module}` `{name}` is not yet on `native`"),
    }
}
