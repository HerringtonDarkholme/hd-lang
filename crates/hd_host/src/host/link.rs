use hd_base::HashSet;
use hd_host_abi::messages;

use hd_engine::{
    Caller, DirectImport, FuncType, ImportType, Linker, StoreContextMut, Val, ValType,
};

use super::Stop;
use super::boundary::{self, Data, Delivery};
use super::call::call;
use super::kind::Kind;
use super::reply::{Ret, Value, int_val};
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

fn unexpected_signature(kind: Kind) -> hd_engine::Error {
    let (module, name) = kind.import_name();
    Stop::Contract(format!(
        "the import `{module}` `{name}` has an unexpected signature"
    ))
    .into()
}

/// One body of a host import call, shared by direct linking ([`resolve_plain`])
/// and `Linker` definition (`define_with`). Malformed result shapes are refused
/// before any provider effect.
fn dispatch_call(
    kind: Kind,
    results: Option<[ValType; 2]>,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
    out: &mut [Val],
) -> hd_engine::Result<Delivery> {
    let Some(rvals) = results else {
        return Err(unexpected_signature(kind));
    };
    let Ret {
        value,
        payload,
        directory,
        #[cfg(windows)]
        server,
    } = call(kind, caller, params)?;
    match (value, out) {
        (Value::Void, []) => {}
        // Native OS-memory buffer-returning imports deliver the reply via
        // VmCtx (REPLY_PTR, REPLY_LEN) and declare zero Wasm results.
        (Value::Int(_), []) if caller.data().is_native_memory() => {}
        (Value::Int(v), [one]) => *one = int_val(rvals[0], v),
        (Value::Pair(s, v), [a, b]) => {
            *a = int_val(rvals[0], i64::from(s));
            *b = int_val(rvals[1], i64::from(v));
        }
        _ => return Err(unexpected_signature(kind)),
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
            let delivery = dispatch_call(kind, results, &mut caller, params, out)?;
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
        boundary::define(
            linker,
            defined,
            (m, n),
            FuncType::clone(&ty),
            (kind.form(), Data::Exchange(kind.input())),
            boundary::Parks::Never,
            move |caller, params, out| dispatch_call(kind, results, caller, params, out),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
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
