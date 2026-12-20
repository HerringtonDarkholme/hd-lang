use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hd_run::Grants;
use hd_testkit::Scratch;

use hd_run_wasmtime::internals::codec::Enc;

use hd_run_wasmtime::internals::fs::api::{call, call_until};

/// A fresh directory under the temporary directory, removed on drop.
pub(crate) fn temp_dir() -> Scratch {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!("hd-fs-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    Scratch::new(&std::env::temp_dir().to_string_lossy(), &name)
}

/// `name` under `dir`, as the text a host call takes.
pub(crate) fn text_path(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

/// The trait key of the `Fs` method `method`.
pub(crate) fn key(method: &str) -> &'static str {
    hd_run_wasmtime::internals::abi::METHODS
        .iter()
        .find(|m| m.name == method && m.trait_.module().starts_with("hd:Fs"))
        .and_then(|m| m.trait_.module().strip_prefix("hd:"))
        .expect("an Fs method")
}

/// The encoded `.Err` of the `FsError` variant `variant` with its one
/// field, `text`.
pub(crate) fn error(text: &str, variant: u64) -> Enc {
    let mut e = Enc::default();
    e.leb(1).leb(variant).str(text);
    e
}

pub(crate) fn invoke(method: &str, path: &str, payload: Option<&[u8]>) -> Enc {
    let mut args = Enc::default();
    args.str(path);
    if let Some(bytes) = payload {
        args.bytes(bytes);
    }
    call(key(method), method, args.done(), &Grants::default()).expect("host call")
}

pub(crate) fn limited(
    method: &str,
    path: &str,
    payload: Option<&[u8]>,
    deadline: Instant,
) -> wasmtime::Result<Enc> {
    let mut args = Enc::default();
    args.str(path);
    if let Some(bytes) = payload {
        args.bytes(bytes);
    }
    call_until(
        key(method),
        method,
        args.done(),
        &Grants::default(),
        Some(deadline),
    )
}

pub(crate) fn assert_time_limit(result: wasmtime::Result<Enc>) {
    let Err(err) = result else {
        panic!("deadline should stop the host call");
    };
    assert!(
        matches!(
            err.downcast_ref::<hd_run_wasmtime::internals::host::Stop>(),
            Some(hd_run_wasmtime::internals::host::Stop::TimeLimit)
        ),
        "{err}"
    );
}
