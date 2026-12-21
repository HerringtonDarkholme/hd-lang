//! `hd_run`: the embedding API (`crates/hd_run_wasmtime/DESIGN.md` §17.9), the poll/wake
//! driver (`crates/hd_wasm/DESIGN.md` §14.4), the test runner core
//! (`docs/compiler/engines-and-test-runner.md` §19), the live-execution journal
//! (`docs/compiler/live-execution.md` §4), and a durable run's journal and
//! directory (`durable`, `runs`; `docs/compiler/durable-runs.md`). No
//! engine lives here: wasmtime is in `hd_run_wasmtime`, the browser's in `hd_web`.

// Only the signal actions are unsafe: their registration (`signals`) and
// the leaked slots they read (`groups`); and on Windows, a run's
// byte-range lock (`runs::sys`).
#![deny(unsafe_code)]

pub mod artifact;
pub mod case;
pub mod durable;
#[cfg(unix)]
pub mod foreground;
pub mod frames;
mod grant;
#[cfg(unix)]
pub mod groups;
mod imports;
pub mod journal;
#[cfg(any(unix, windows))]
pub mod process_path;
pub mod replay;
pub mod runs;
#[cfg(any(unix, windows))]
pub mod signals;
pub mod stdio;
pub mod tests_model;

pub use grant::{
    Consent, GrantValue, Grants, Limit, ListenRefusal, PackageRefusal, SERVER_HOST, SERVER_PORT,
    env_notice, lexical_path, refused_path, resolve_path,
};
pub use hd_base::path::{canonicalize, plain_path};
pub use imports::{metadata_projection, module_exports, module_imports, needs, unknown_import};

use std::task::Poll;

use hd_base::{NotImplemented, StageResult};
use hd_cache::CacheStore;

/// Native symbol registration, opt-in through `HD_PROFILE` at build and run time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NativeProfiler {
    PerfMap,
    JitDump,
}

impl NativeProfiler {
    /// Selects exact opt-in values; unset or unrelated values keep defaults.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        match std::env::var("HD_PROFILE").as_deref() {
            Ok("perfmap") => Some(Self::PerfMap),
            Ok("jitdump") => Some(Self::JitDump),
            _ => None,
        }
    }
}

/// A panic as the runner reports it (§16.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanicReport {
    pub category: String,
    pub message: String,
    pub sites: Vec<(u32, u32)>,
}

/// How a run or a case ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Exit(u8),
    Panic(PanicReport),
    Internal(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    NotHd(String),
    Engine(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// A capability the program imports is not granted (§17.7): startup refusal.
    Refused(String),
    Engine(String),
}

/// Resource limits (§17.8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub fuel: Option<u64>,
    pub wall_ms: Option<u64>,
}

pub struct HostSetup {
    pub grants: Grants,
    pub limits: Limits,
    /// The program's arguments, the words after `--` (`cli.args.pass`),
    /// which an `Args` provider hands to the program.
    pub args: Vec<String>,
    /// What `Args.program` returns: the FILE or NAME the command ran
    /// (the default profile's `Args`, `cli.host.default-profile`).
    pub program: String,
}

/// A running instance (§17.9).
pub trait Instance {
    fn init(&mut self) -> Outcome;
    fn poll(&mut self) -> Poll<Outcome>;
    fn wake(&mut self, handles: &[u32]);
    /// Handles completed since the last call: the reactor's batch.
    fn completed(&mut self) -> Vec<u32>;
}

/// An engine: wasmtime natively, the JS host in the browser.
pub trait Engine: Send + Sync {
    type Module: Send + Sync;
    fn load(&self, wasm: &[u8], cache: &dyn CacheStore) -> Result<Self::Module, LoadError>;
    fn instantiate(
        &self,
        m: &Self::Module,
        host: &HostSetup,
    ) -> Result<Box<dyn Instance>, StartError>;
}

/// The poll/wake driver (§14.4): poll until ready; between polls, wake
/// the instance with the handles its host operations completed. A poll
/// that returns pending with nothing to wake is a deadlock (§14.8).
pub fn drive(inst: &mut dyn Instance, max_polls: usize) -> Outcome {
    for _ in 0..max_polls {
        match inst.poll() {
            Poll::Ready(o) => return o,
            Poll::Pending => {
                let batch = inst.completed();
                if batch.is_empty() {
                    return Outcome::Panic(PanicReport {
                        category: hd_host_abi::messages::DEADLOCK_CATEGORY.into(),
                        message: hd_host_abi::messages::DEADLOCK.into(),
                        sites: vec![],
                    });
                }
                inst.wake(&batch);
            }
        }
    }
    Outcome::Internal("poll limit reached".into())
}

/// Runs a whole program: the engine-independent part of `hd run`.
pub fn run_program<E: Engine>(
    engine: &E,
    wasm: &[u8],
    cache: &dyn CacheStore,
    host: &HostSetup,
) -> StageResult<Outcome> {
    let m = engine
        .load(wasm, cache)
        .map_err(|e| NotImplemented::new(hd_base::Stage::Run, format!("load: {e:?}")))?;
    let mut inst = engine
        .instantiate(&m, host)
        .map_err(|e| NotImplemented::new(hd_base::Stage::Run, format!("start: {e:?}")))?;
    match inst.init() {
        Outcome::Exit(0) => Ok(drive(inst.as_mut(), 1 << 20)),
        other => Ok(other),
    }
}

#[cfg(test)]
mod tests {
    use super::{Instance, Outcome, drive};
    use std::task::Poll;

    struct Fake {
        polls: u32,
        woke: Vec<u32>,
    }
    impl Instance for Fake {
        fn init(&mut self) -> Outcome {
            Outcome::Exit(0)
        }
        fn poll(&mut self) -> Poll<Outcome> {
            self.polls += 1;
            if self.polls == 3 {
                Poll::Ready(Outcome::Exit(0))
            } else {
                Poll::Pending
            }
        }
        fn wake(&mut self, h: &[u32]) {
            self.woke.extend_from_slice(h);
        }
        fn completed(&mut self) -> Vec<u32> {
            vec![self.polls]
        }
    }

    #[test]
    fn driver_wakes_until_ready() {
        let mut f = Fake {
            polls: 0,
            woke: vec![],
        };
        assert_eq!(drive(&mut f, 10), Outcome::Exit(0));
        assert_eq!(f.woke, [1, 2]);
    }
}
