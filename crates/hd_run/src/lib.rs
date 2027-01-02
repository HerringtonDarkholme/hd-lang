//! `hd_run`: the embedding API (`crates/hd_host/DESIGN.md` §17.9), the poll/wake
//! driver (`docs/compiler/wasm.md` §14.4), the test runner core
//! (`docs/compiler/engines-and-test-runner.md` §19), and what a host and the
//! record of a durable run or a REPL's session say to each other (`durable`;
//! `docs/compiler/durable-runs.md`, `docs/compiler/live-execution.md` §4). No
//! engine lives here: hd's own is in `hd_host`.

// Only the signal actions are unsafe: their registration (`signals`) and
// the leaked slots they read (`groups`).
#![deny(unsafe_code)]

pub mod artifact;
pub mod case;
pub mod durable;
#[cfg(unix)]
pub mod foreground;
mod grant;
#[cfg(unix)]
pub mod groups;
mod imports;
/// The names that the launcher has for a session's record.
pub mod journal {
    pub use crate::durable::{End, SharedStage};
}
#[cfg(any(unix, windows))]
pub mod process_path;
#[cfg(any(unix, windows))]
pub mod signals;
pub mod stdio;

pub use grant::{
    Consent, Grants, Limit, ListenRefusal, PackageRefusal, Reach, SERVER_HOST, SERVER_PORT,
    env_notice, refused_path, resolve_path,
};
pub use hd_base::path::{canonicalize, plain_path};
pub use imports::{
    StartupSummary, cut_section, line_sections, metadata_projection, module_exports,
    module_imports, sections_of, validate_startup_metadata,
};

/// A frame of an engine's backtrace: function index, module byte offset.
pub type RawFrame = (u32, u32);

use std::task::Poll;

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

/// A guest exit stays distinct from a host termination with the same status.
/// The host streams guest diagnostics in order. Only driver diagnostics that
/// have not yet been streamed need writing at the consumer boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
pub enum RunEnd {
    Exit(u8),
    Panic {
        category: String,
        message: String,
        frames: Vec<(u32, u32)>,
        reported: bool,
    },
    Cancelled,
    Stopped,
    Diverged,
    Internal(String),
}

impl RunEnd {
    #[must_use]
    pub fn status(&self) -> u8 {
        match self {
            Self::Exit(code) => *code,
            Self::Panic { .. } | Self::Stopped => 3,
            Self::Cancelled => 130,
            Self::Diverged | Self::Internal(_) => 1,
        }
    }

    /// Report an unstreamed diagnostic once. Setup failures use the
    /// caller's error channel, which adds its own file or command context.
    pub fn report(&self, write: impl FnOnce(&str)) -> Result<u8, String> {
        match self {
            Self::Internal(error) => return Err(error.clone()),
            Self::Panic {
                category,
                message,
                reported: false,
                ..
            } => write(&format!("panic: {category}: {message}\n")),
            Self::Exit(_)
            | Self::Cancelled
            | Self::Stopped
            | Self::Diverged
            | Self::Panic { reported: true, .. } => (),
        }
        Ok(self.status())
    }
}

/// Previous name retained for embedders.
pub use RunEnd as Outcome;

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
    fn init(&mut self) -> RunEnd;
    fn poll(&mut self) -> Poll<RunEnd>;
    fn wake(&mut self, handles: &[u32]);
    /// Handles completed since the last call: the reactor's batch.
    fn completed(&mut self) -> Vec<u32>;
}

/// The poll/wake driver (§14.4): poll until ready; between polls, wake
/// the instance with the handles its host operations completed. A poll
/// that returns pending with nothing to wake is a deadlock (§14.8).
pub fn drive(inst: &mut dyn Instance, max_polls: usize) -> RunEnd {
    for _ in 0..max_polls {
        match inst.poll() {
            Poll::Ready(o) => return o,
            Poll::Pending => {
                let batch = inst.completed();
                if batch.is_empty() {
                    return RunEnd::Panic {
                        category: hd_host_abi::messages::DEADLOCK_CATEGORY.into(),
                        message: hd_host_abi::messages::DEADLOCK.into(),
                        frames: vec![],
                        reported: false,
                    };
                }
                inst.wake(&batch);
            }
        }
    }
    RunEnd::Internal("poll limit reached".into())
}

#[cfg(test)]
mod tests {
    use super::{Instance, RunEnd, drive};
    use std::task::Poll;

    struct Fake {
        polls: u32,
        woke: Vec<u32>,
    }
    impl Instance for Fake {
        fn init(&mut self) -> RunEnd {
            RunEnd::Exit(0)
        }
        fn poll(&mut self) -> Poll<RunEnd> {
            self.polls += 1;
            if self.polls == 3 {
                Poll::Ready(RunEnd::Exit(0))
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
        assert_eq!(drive(&mut f, 10), RunEnd::Exit(0));
        assert_eq!(f.woke, [1, 2]);
    }
}

#[cfg(test)]
mod run_end_tests {
    use super::RunEnd;

    #[test]
    fn embedded_run_status() {
        let panic = RunEnd::Panic {
            category: String::new(),
            message: String::new(),
            frames: vec![],
            reported: true,
        };
        let expected = format!(
            r#"// Generated by hd_run's embedded_run_status test for standalone JS hosts.
export function runStatus(end: "Panic" | "Cancelled" | "Stopped"): number {{
  switch (end) {{
    case "Panic":
      return {};
    case "Cancelled":
      return {};
    case "Stopped":
      return {};
  }}
}}
"#,
            panic.status(),
            RunEnd::Cancelled.status(),
            RunEnd::Stopped.status()
        );
        let file =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/gen/run-status.ts");
        if std::env::var_os("HD_UPDATE_RUN_STATUS").is_some() {
            assert!(std::fs::write(&file, &expected).is_ok());
        }
        assert_eq!(std::fs::read_to_string(file).ok(), Some(expected));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn guest_exits_do_not_imply_a_host_stop() -> Result<(), serde_json::Error> {
        for code in [3, 130] {
            let end: RunEnd = serde_json::from_str(&format!(r#"{{"Exit":{code}}}"#))?;
            assert_eq!(end, RunEnd::Exit(code));
            assert_eq!(end.status(), code);
        }
        let end: RunEnd = serde_json::from_str(
            r#"{"Panic":{"category":"test","message":"a: b","frames":[[2,17]],"reported":true}}"#,
        )?;
        let mut err = String::new();
        assert_eq!(end.report(|s| err.push_str(s)), Ok(3));
        assert!(err.is_empty());
        Ok(())
    }
}
