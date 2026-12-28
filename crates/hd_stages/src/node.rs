//! Node processes that `hd` starts: the host they run (`host/*.ts`, plain
//! JavaScript here), how one starts and ends, and the runner of the ported
//! stages on it ([`NodeStages`]).

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

mod job;
mod stages;

pub use job::{NodeChild, spawn};
pub use stages::{NodeStages, keep_host};

include!(concat!(env!("OUT_DIR"), "/host.rs"));

/// What to say when there is no `node` to start.
#[must_use]
pub fn no_node(error: &std::io::Error) -> String {
    format!(
        "the Node engine cannot start: no `node` program is on PATH ({error}); install Node.js {NODE_ENGINE} or later"
    )
}

/// V8's stack in KiB for the program's Wasm on Node's main thread: 16 MiB,
/// as wasmtime's `max_wasm_stack` and a worker thread's (`host/run-support.ts`
/// `PROGRAM_STACK`, #2396). V8 trusts the flag, so the thread must be larger:
/// [`command`] raises the stack limit Node's process starts with to
/// twice this, and passes the flag only when it could.
#[cfg(unix)]
const NODE_STACK_KIB: u64 = 16 << 10;
const NODE_STACK: &str = "--stack-size=16384";

/// `node`, the program, with the stack of the programs it runs
/// ([`NODE_STACK_KIB`]).
#[must_use]
pub fn command(node: &OsStr) -> Command {
    // cost: one getrlimit and at most one setrlimit per `hd` process.
    let mut command = Command::new(node);
    // A host must never inherit ownership of its caller's process group.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command.args(flags());
    command
}

/// The flags of a Node that runs programs: their stack ([`NODE_STACK_KIB`]).
#[must_use]
pub fn flags() -> &'static [&'static str] {
    if node_stack_raised() {
        &[NODE_STACK]
    } else {
        &[]
    }
}

/// Whether this process's stack limit, which Node's main thread inherits,
/// is at least twice [`NODE_STACK_KIB`], raised once if the hard limit
/// allows. Unlimited counts as enough.
#[cfg(unix)]
fn node_stack_raised() -> bool {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    static RAISED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RAISED.get_or_init(|| {
        let want = (2 * NODE_STACK_KIB) << 10;
        let now = getrlimit(Resource::Stack);
        if now.current.is_none_or(|current| current >= want) {
            return true;
        }
        now.maximum.is_none_or(|maximum| maximum >= want)
            && setrlimit(
                Resource::Stack,
                Rlimit {
                    current: Some(want),
                    maximum: now.maximum,
                },
            )
            .is_ok()
    })
}

/// Elsewhere Node keeps V8's own stack: the main thread's size is fixed
/// when `node` is linked.
#[cfg(not(unix))]
fn node_stack_raised() -> bool {
    false
}

/// The test host's exit status when `node` is older than [`NODE_ENGINE`]
/// (`host/test.ts`).
pub const OLD_NODE: i32 = 78;

/// Publish a new file: running native images keep their existing mapping.
///
/// # Errors
/// The file cannot be written.
pub fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let temp = path.with_extension(format!("pending-{}-{nanos}-{serial}", std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(|e| format!("{}: {e}", path.display()))
}
