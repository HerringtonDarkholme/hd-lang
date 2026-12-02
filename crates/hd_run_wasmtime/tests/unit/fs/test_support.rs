use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hd_run::Grants;

use hd_run_wasmtime::internals::codec::Enc;

use hd_run_wasmtime::internals::fs::api::{call, call_until};

pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "hd-fs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create test directory");
        Self(path)
    }

    pub(crate) fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The trait key of the `Fs` method `method`.
pub(crate) fn key(method: &str) -> &'static str {
    hd_run_wasmtime::internals::abi::METHODS
        .iter()
        .find(|m| m.name == method && m.module.starts_with("hd:Fs"))
        .and_then(|m| m.module.strip_prefix("hd:"))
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

/// The modification timestamp appended to an Entry, from the same
/// filesystem metadata as the provider, without changing the file. Its
/// callers are symlink tests, which run on Unix only.
#[cfg(unix)]
pub(crate) fn modified(e: &mut Enc, path: impl AsRef<std::path::Path>) {
    use hd_run_wasmtime::internals::codec::Wire;
    let time = fs::symlink_metadata(path).unwrap().modified().unwrap();
    let millis = i64::try_from(
        time.duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    e.leb(1);
    millis.enc(e);
}

/// Appends an `Entry`'s `mode`: the permission bits of the entry at `path`
/// itself (`std-fs.entry.mode`). Its callers are the symlink tests beside
/// `modified`'s, which run on Unix only.
#[cfg(unix)]
pub(crate) fn mode(e: &mut Enc, path: impl AsRef<std::path::Path>) {
    let bits: u32 =
        std::os::unix::fs::MetadataExt::mode(&fs::symlink_metadata(path).unwrap()) & 0o7777;
    e.leb(1).leb(u64::from(bits));
}

/// The change timestamp of the entry itself, for the scoped/ambient symlink
/// byte-protocol cases. ctime is independent of modification/birth time.
#[cfg(unix)]
pub(crate) fn changed(e: &mut Enc, path: impl AsRef<std::path::Path>) {
    use hd_run_wasmtime::internals::codec::Wire;
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::symlink_metadata(path).unwrap();
    let nanos = i128::from(metadata.ctime()) * 1_000_000_000 + i128::from(metadata.ctime_nsec());
    let millis = i64::try_from(nanos / 1_000_000).unwrap();
    e.leb(1);
    millis.enc(e);
}

#[cfg(unix)]
#[path = "../../support/identity.rs"]
mod identity;

#[cfg(unix)]
pub(crate) fn file_id(e: &mut Enc, path: impl AsRef<std::path::Path>) {
    use hd_run_wasmtime::internals::codec::Wire;
    let value = identity::file_id(path.as_ref())
        .expect("identity metadata")
        .map(|(volume, index)| hd_run_wasmtime::internals::abi::FileId { volume, index });
    value.enc(e);
}
