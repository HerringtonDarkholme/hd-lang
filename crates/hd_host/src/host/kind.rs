use hd_engine::ValType;

use super::boundary::Form;
use crate::abi::{HostMethod, METHODS, Output, Trait};
use crate::profiles::{self, RuntimeProfile};

/// The imports that run on `native`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    /// A host method of the ABI model (`abi.rs`): its one import, or its
    /// `.start`, or its `.finish` when `finish`.
    Host {
        method: &'static HostMethod,
        finish: bool,
    },
    Fixture {
        method: profiles::Method,
        finish: bool,
    },
    Rt(Rt),
    Prim(Prim),
}

/// An `hd:rt` import (`rt.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rt {
    Block,
    Abort,
    Stderr,
    Stdout,
    Panic,
    Fact,
    HashSeed,
    /// A program's shared heap (`module.rt.thread.heap`): a memory, which
    /// the instance's engine links itself.
    Heap,
    ThreadSpawn,
    /// A task's wait for a thread's end: its `.start`, or its `.finish`.
    ThreadWatch {
        finish: bool,
    },
    PathIsWindows,
    /// What the host has for a native program that is about to wait for the
    /// system itself (`Host::idle`).
    Idle,
    /// What a native program says of a child process that it starts itself
    /// (`process::own::Children`).
    Child,
    /// A name that a native program looks up itself (`names::look_up`).
    Names,
    /// The calls of another instance, which this one serves (`crate::served`).
    Served,
    /// The file to close once the program is to stop (`names::tell_stop`).
    Stop,
    /// The worker that a native program has (`workers::start`).
    Worker,
    /// Whether this host runs a step in an instance of its own.
    StepMode,
    /// A step's run in an instance of its own: its `.start`, or its
    /// `.finish`.
    Step {
        finish: bool,
    },
}

/// An `hd:prim` import (`rt.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prim {
    Lower,
    Upper,
    SnapshotUpdate,
    /// What a program may reach by its own calls of a capability (`Host::scope`).
    Scope,
}

/// Which journal row a call of an import writes (`docs/compiler/live-execution.md` §4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Record {
    /// None: the `hd:prim` functions answer from their arguments alone,
    /// and `hd:rt` `fact` only marks where a facts body runs, so a replay
    /// makes them again.
    Skip,
    Call,
    Finish,
    Block,
    Abort,
}

impl Kind {
    /// The `(module, name)` of this import, computed on demand for contract
    /// diagnostics so direct linking retains zero import strings on the happy path.
    pub(crate) fn import_name(self) -> (&'static str, std::borrow::Cow<'static, str>) {
        match self {
            Self::Host { method, finish } => {
                let name = if method.waits {
                    let suffix = if finish { "finish" } else { "start" };
                    std::borrow::Cow::Owned(format!("{}.{suffix}", method.name))
                } else {
                    std::borrow::Cow::Borrowed(method.name)
                };
                (method.trait_.module(), name)
            }
            Self::Fixture { method, finish } => {
                let (m, n) = profiles::import_name(method, finish);
                (m, std::borrow::Cow::Borrowed(n))
            }
            Self::Rt(target) => RUNTIME
                .iter()
                .find(|(_, _, kind)| matches!(kind, Kind::Rt(r) if *r == target))
                .map_or(("hd:rt", std::borrow::Cow::Borrowed("")), |(m, n, _)| {
                    (*m, std::borrow::Cow::Borrowed(*n))
                }),
            Self::Prim(target) => RUNTIME
                .iter()
                .find(|(_, _, kind)| matches!(kind, Kind::Prim(p) if *p == target))
                .map_or(("hd:prim", std::borrow::Cow::Borrowed("")), |(m, n, _)| {
                    (*m, std::borrow::Cow::Borrowed(*n))
                }),
        }
    }

    pub(crate) fn record(self) -> Record {
        match self {
            Self::Prim(_)
            | Self::Rt(
                Rt::Fact
                | Rt::Heap
                | Rt::ThreadSpawn
                | Rt::ThreadWatch { .. }
                | Rt::StepMode
                | Rt::Idle
                | Rt::Child
                | Rt::Names
                | Rt::Served
                | Rt::Stop
                | Rt::Worker,
            ) => Record::Skip,
            Self::Rt(Rt::Step { finish: true }) => Record::Finish,
            Self::Rt(Rt::Block) => Record::Block,
            Self::Rt(Rt::Abort) => Record::Abort,
            Self::Fixture { finish: true, .. } | Self::Host { finish: true, .. } => Record::Finish,
            _ => Record::Call,
        }
    }

    /// How a call uses this import, for a durable engine
    /// (`boundary.rs`): a `.finish` and `abort` name their handle first.
    pub(crate) fn form(self) -> Form {
        match self {
            Self::Rt(Rt::Block) => Form::Wait,
            Self::Rt(Rt::Abort) => Form::Abort,
            Self::Host { finish: true, .. }
            | Self::Fixture { finish: true, .. }
            | Self::Rt(Rt::ThreadWatch { finish: true } | Rt::Step { finish: true }) => {
                Form::Finish
            }
            Self::Host { method, .. } if method.waits => Form::Start,
            Self::Fixture { method, .. } if method.is_waiting() => Form::Start,
            Self::Rt(Rt::ThreadWatch { finish: false } | Rt::Step { finish: false }) => Form::Start,
            _ => Form::Call,
        }
    }

    /// The parameter that holds the length of the exchange buffer bytes a
    /// call reads as its argument (`call.rs` reads them), if it reads any.
    /// With the scalar parameters they are the call's request, which a
    /// journal records and a replay compares.
    pub(crate) fn input(self) -> Option<usize> {
        match self {
            // After its scalar parameters, when it takes a structured one.
            Self::Host {
                method,
                finish: false,
            } => method.input.map(usize::from),
            Self::Rt(Rt::Stderr | Rt::Stdout | Rt::Step { finish: false })
            | Self::Prim(Prim::Lower | Prim::Upper | Prim::SnapshotUpdate | Prim::Scope) => Some(0),
            _ => None,
        }
    }

    /// Whether `results` are this import's result shape, checked before
    /// any provider effect. Integer width compatibility is retained;
    /// floats/references are never silently filled with integer values.
    ///
    /// In native OS-memory mode (`native_mem`), buffer-returning imports write
    /// their reply directly into `VmCtx` (`REPLY_PTR`, `REPLY_LEN`) and declare
    /// zero Wasm results (`results.is_empty()`).
    pub(crate) fn takes_results(self, results: &[ValType], native_mem: bool) -> bool {
        let integer = |ty: &ValType| matches!(ty, ValType::I32 | ValType::I64);
        let pair = || match results {
            [status, value] => integer(status) && integer(value),
            _ => false,
        };
        let int_or_native_buf =
            || matches!(results, [value] if integer(value)) || (native_mem && results.is_empty());
        match self {
            Self::Host {
                method,
                finish: false,
            } => match method.output {
                Output::Pair => pair(),
                Output::Void => results.is_empty(),
                Output::F64 => matches!(results, [ValType::F64]),
                Output::Int => int_or_native_buf(),
            },
            Self::Host { finish: true, .. } => int_or_native_buf(),
            Self::Rt(
                Rt::Abort
                | Rt::Stderr
                | Rt::Stdout
                | Rt::Panic
                | Rt::Fact
                | Rt::Child
                | Rt::Names
                | Rt::Stop
                | Rt::Worker,
            ) => results.is_empty(),
            Self::Rt(Rt::ThreadWatch { finish: false } | Rt::Step { finish: false }) => pair(),
            Self::Fixture { method, finish } if !finish && method.is_waiting() => pair(),
            Self::Fixture { .. } => int_or_native_buf(),
            Self::Prim(Prim::Lower | Prim::Upper | Prim::Scope) => int_or_native_buf(),
            _ => matches!(results, [value] if integer(value)),
        }
    }

    /// A host method of the ABI model by its import's module and name: one
    /// that never waits by its own name, one that may by `.start` and
    /// `.finish`.
    fn host(module: &str, name: &str) -> Option<Kind> {
        let target = Trait::from_key(module.strip_prefix("hd:")?)?;
        // A name is split once, not once a method: a start looks up each import.
        let (base, finish) = match (name.strip_suffix(".start"), name.strip_suffix(".finish")) {
            (Some(base), _) => (base, Some(false)),
            (_, Some(base)) => (base, Some(true)),
            _ => (name, None),
        };
        let method = METHODS.iter().find(|method| {
            method.trait_ == target && method.waits == finish.is_some() && method.name == base
        })?;
        Some(Kind::Host {
            method,
            finish: finish.unwrap_or(false),
        })
    }

    /// Whether no grant names `module`'s trait (`table.runners`).
    fn ungranted(module: &str) -> bool {
        module
            .strip_prefix("hd:")
            .and_then(Trait::from_key)
            .is_some_and(Trait::is_runner)
    }

    /// Whether `module` is a test runner's (`std.testing.*`), which only a test binds.
    fn runner(module: &str) -> bool {
        module
            .strip_prefix("hd:")
            .and_then(Trait::from_key)
            .is_some_and(Trait::is_test_runner)
    }

    #[cfg(feature = "compiler")]
    pub(crate) fn with_test(
        module: &str,
        name: &str,
        kind: crate::test_engine::TestHostKind,
    ) -> Option<Self> {
        if Self::runner(module) {
            return Self::host(module, name);
        }
        // A unit test gets no provider of a granted trait. The traits no
        // grant names (`Trait::is_runner`), such as a step instance's
        // `WorkerPort`, it links as an integration test does.
        if kind == crate::test_engine::TestHostKind::Unit
            && !matches!(module, "hd:rt" | "hd:prim")
            && !Self::ungranted(module)
        {
            return None;
        }
        Self::with_profile(module, name, kind.profile())
    }
    pub(crate) fn with_profile(module: &str, name: &str, profile: RuntimeProfile) -> Option<Self> {
        Self::of(module, name)
            .or_else(|| {
                profile
                    .waiting(module, name)
                    .map(|(method, finish)| Self::Fixture { method, finish })
            })
            .or_else(|| {
                profile.method(module, name).map(|method| Self::Fixture {
                    method,
                    finish: false,
                })
            })
    }

    fn of(module: &str, name: &str) -> Option<Kind> {
        if matches!(module, "hd:rt" | "hd:prim") {
            return RUNTIME
                .iter()
                .find(|(m, n, _)| *m == module && *n == name)
                .map(|(_, _, kind)| *kind);
        }
        if Self::runner(module) {
            return None;
        }
        Self::host(module, name)
    }

    /// The module and name of every import a run with `profile` defines:
    /// each host method's (`.start` and `.finish` for one that may wait),
    /// the runtime's, and the profile's fixtures. `hd:rt` `heap` is a
    /// memory.
    #[cfg(feature = "testing")]
    pub(crate) fn imports(profile: RuntimeProfile) -> Vec<(&'static str, String)> {
        let mut all = Vec::new();
        for method in METHODS.iter().filter(|m| !m.trait_.is_test_runner()) {
            if method.waits {
                all.push((method.trait_.module(), format!("{}.start", method.name)));
                all.push((method.trait_.module(), format!("{}.finish", method.name)));
            } else {
                all.push((method.trait_.module(), method.name.to_owned()));
            }
        }
        all.extend(
            RUNTIME
                .iter()
                .filter(|(_, _, kind)| !matches!(kind, Kind::Rt(Rt::Heap)))
                .map(|(m, n, _)| (*m, (*n).to_owned())),
        );
        all.extend(profile.imports().map(|(m, n)| (m, n.to_owned())));
        all
    }
}

/// The imports no host trait owns (`rt.rs`).
#[rustfmt::skip]
const RUNTIME: [(&str, &str, Kind); 25] = [
    ("hd:rt", "block", Kind::Rt(Rt::Block)),
    ("hd:rt", "abort", Kind::Rt(Rt::Abort)),
    ("hd:rt", "stderr", Kind::Rt(Rt::Stderr)),
    ("hd:rt", "stdout", Kind::Rt(Rt::Stdout)),
    ("hd:rt", "panic", Kind::Rt(Rt::Panic)),
    ("hd:rt", "fact", Kind::Rt(Rt::Fact)),
    ("hd:rt", "hash_seed", Kind::Rt(Rt::HashSeed)),
    ("hd:rt", "path_is_windows", Kind::Rt(Rt::PathIsWindows)),
    ("hd:rt", "heap", Kind::Rt(Rt::Heap)),
    ("hd:rt", "thread_spawn", Kind::Rt(Rt::ThreadSpawn)),
    ("hd:rt", "thread_watch.start", Kind::Rt(Rt::ThreadWatch { finish: false })),
    ("hd:rt", "thread_watch.finish", Kind::Rt(Rt::ThreadWatch { finish: true })),
    ("hd:rt", "step_mode", Kind::Rt(Rt::StepMode)),
    ("hd:rt", "step.start", Kind::Rt(Rt::Step { finish: false })),
    ("hd:rt", "step.finish", Kind::Rt(Rt::Step { finish: true })),
    ("hd:rt", "idle", Kind::Rt(Rt::Idle)),
    ("hd:rt", "child", Kind::Rt(Rt::Child)),
    ("hd:rt", "names", Kind::Rt(Rt::Names)),
    ("hd:rt", "served", Kind::Rt(Rt::Served)),
    ("hd:rt", "stop", Kind::Rt(Rt::Stop)),
    ("hd:rt", "worker", Kind::Rt(Rt::Worker)),
    ("hd:prim", "string_lower", Kind::Prim(Prim::Lower)),
    ("hd:prim", "string_upper", Kind::Prim(Prim::Upper)),
    ("hd:prim", "snapshot_update", Kind::Prim(Prim::SnapshotUpdate)),
    ("hd:prim", "host_scope", Kind::Prim(Prim::Scope)),
];

/// Whether an import runs on `native`.
#[must_use]
pub fn supported(module: &str, name: &str, profile: RuntimeProfile) -> bool {
    Kind::with_profile(module, name, profile).is_some()
}
