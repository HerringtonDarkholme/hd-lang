//! Node as an `hd_run::Engine` (`f1c55020:future-work/compiler/build-order.md` §22: until wasmtime is an
//! approved dependency, `hd run` and `hd test` run on V8 through Node).
//! The JS host (`host/*.ts`) is embedded as plain JavaScript, stripped of
//! its types at build time (`build.rs`), so the binary is relocatable and
//! no run pays Node's type stripping.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;

use hd_cache::CacheStore;
use hd_host_abi::schema::{Identity, Interface};
use hd_run::{Engine, Grants, HostSetup, Instance, Limit, LoadError, Outcome, StartError};
use serde_json::Value;

use crate::report::quote;

include!(concat!(env!("OUT_DIR"), "/host.rs"));

/// Node as the engine. `trace` receives the Wasm frames of a trap the run
/// ended in, innermost first, which the caller symbolizes
/// (`flow.panic.report`).
#[derive(Default)]
pub struct NodeEngine {
    pub trace: Arc<Mutex<Vec<(u32, u32)>>>,
    pub host_providers: Vec<HostProvider>,
}

/// A provider selected from the declaring package after root manifest consent.
#[derive(Clone)]
pub struct HostProvider {
    pub module: String,
    pub grant_path: String,
    pub path: PathBuf,
}

/// The selected host packages indexed once for provider selection: each
/// package by its ABI identity (package and version, hashed once per
/// package rather than once per required trait), and each package's
/// `[host]` entries by trait path. The first package or entry of a key
/// wins, as a front-to-back search would find it. Cost: O((P + E) log)
/// to build for P packages and E entries, O(log) per lookup.
struct Providers<'a> {
    packages: BTreeMap<(String, String), &'a hd_driver::HostPackage>,
    entries: BTreeMap<(u16, &'a str), &'a hd_project::HostProvider>,
}

impl<'a> Providers<'a> {
    fn new(packages: &'a [hd_driver::HostPackage]) -> Self {
        let mut index = Providers {
            packages: BTreeMap::new(),
            entries: BTreeMap::new(),
        };
        for package in packages {
            // `None` only for a selected version without `@`, which no
            // trait identity can name, as before.
            if let Some(id) = package.trait_identity("") {
                index
                    .packages
                    .entry((id.package, id.version))
                    .or_insert(package);
            }
            let entries = package
                .declarations
                .as_ref()
                .and_then(|d| d.providers.as_deref())
                .unwrap_or_default();
            for entry in entries {
                index
                    .entries
                    .entry((package.package, entry.trait_path.as_str()))
                    .or_insert(entry);
            }
        }
        index
    }

    /// The package whose ABI identity `identity` names.
    fn package(&self, identity: &Identity) -> Option<&'a hd_driver::HostPackage> {
        self.packages
            .get(&(identity.package.clone(), identity.version.clone()))
            .copied()
    }

    /// `package`'s `[host]` entry for `trait_path`.
    fn entry(
        &self,
        package: &hd_driver::HostPackage,
        trait_path: &str,
    ) -> Option<&'a hd_project::HostProvider> {
        self.entries.get(&(package.package, trait_path)).copied()
    }
}

/// Why no provider was selected, with the refusal's diagnostic code.
pub(crate) struct Refusal(Option<hd_diag::Code>, String);

impl Refusal {
    pub(crate) fn new(code: Option<hd_diag::Code>, message: impl Into<String>) -> Self {
        Self(code, message.into())
    }

    pub(crate) fn for_trait(self, name: &str) -> Self {
        Self(self.0, format!("{}; trait `{name}`", self.1))
    }

    /// The refusal's message.
    pub(crate) fn message(&self) -> &str {
        &self.1
    }

    /// The refusal as the diagnostic `hd` reports.
    pub(crate) fn diag(&self) -> crate::report::Diag {
        crate::report::Diag::error(self.0, &self.1)
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self(None, message)
    }
}

/// The library of one C-bound root trait, selected from its declaring
/// package's `native/<target-triple>/` folder (`cli.host.c.file`).
#[derive(Clone, Debug)]
// A build without Wasmtime selects them only to refuse a missing file.
#[cfg_attr(not(feature = "wasmtime"), allow(dead_code))]
pub struct CLibrary {
    pub module: String,
    pub path: PathBuf,
    /// The `c` of the trait's `[host]` entry.
    pub name: String,
    /// The declaring package, as its manifest names it.
    pub package: String,
    pub triple: String,
}

/// The target triple this `hd` runs on, whose folder holds a C provider.
pub(crate) const TARGET_TRIPLE: &str = env!("HD_TARGET_TRIPLE");

/// The file name of the C library `name` on this target: `libNAME.so`,
/// `libNAME.dylib` or `NAME.dll` (`cli.host.c.file`).
pub(crate) fn c_file(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.dll")
    } else if cfg!(target_vendor = "apple") {
        format!("lib{name}.dylib")
    } else {
        format!("lib{name}.so")
    }
}

/// The libraries of the module's C-bound root traits, selected after the
/// root manifest's consent, from each declaring package's
/// `native/<target-triple>/` folder (`cli.host.c.file`). A missing file
/// refuses the run before the guest starts, naming the package, the triple
/// and the trait (`cli.host.c.library-missing`). Nothing is loaded here.
/// Cost: as [`manifest_providers`], one lookup per C-bound root.
pub(crate) fn manifest_c_libraries(
    contract: Option<&hd_host_abi::schema::Contract>,
    tables: &[hd_host_abi::c::Table],
    program: Option<&crate::disk::Program>,
    grants: &Grants,
) -> Result<Vec<CLibrary>, Refusal> {
    let Some(contract) = contract.filter(|_| !tables.is_empty()) else {
        return Ok(Vec::new());
    };
    let c: std::collections::BTreeSet<&str> = tables.iter().map(|t| t.module.as_str()).collect();
    let providers = Providers::new(program.map_or(&[][..], |p| &p.host_packages[..]));
    let mut selected = Vec::new();
    for interface in contract
        .interfaces
        .iter()
        .filter(|i| !i.handle && c.contains(i.module.as_str()))
    {
        let name = interface.identity.to_string();
        grants
            .consent
            .package(interface)
            .map_err(|why| why.message(interface))?;
        let identity = &interface.identity;
        let package = providers.package(identity).ok_or_else(|| {
            format!(
                "no selected package manifest provides {name}; run this program in its app package"
            )
        })?;
        let root = program
            .and_then(|p| p.package_directory(package.package))
            .ok_or_else(|| format!("no package directory provides {name}"))?;
        let entry = providers
            .entry(package, &identity.trait_path)
            .ok_or_else(|| format!("{} has no `[host]` entry for {name}", package.manifest))?;
        let Some(library) = &entry.c else {
            return Err(format!(
                "{}:{}: {name} was built for a C provider, and its `[host]` entry names none; rebuild the program",
                package.manifest, entry.line
            )
            .into());
        };
        let package_name = crate::disk::package_name(root).unwrap_or_default();
        let path = crate::native_assets::library(
            root,
            package.versioned_source.as_deref(),
            &package_name,
            library,
            &program
                .ok_or_else(|| "no consumer package for native asset pin".to_owned())?
                .dependency_sums,
        )
        .map_err(|error| error.for_trait(&name))?;
        selected.push(CLibrary {
            module: interface.module.clone(),
            path,
            name: library.clone(),
            package: package_name,
            triple: TARGET_TRIPLE.to_owned(),
        });
    }
    Ok(selected)
}

/// Resolve only reachable package providers. A CLI flag cannot supply the
/// missing manifest consent, and no provider module is imported here. A
/// trait whose `[host]` entry names only a C library has no provider on a
/// JavaScript host (`cli.host.c.engine`): `native-provider-missing`.
pub(crate) fn manifest_providers(
    contract: Option<&hd_host_abi::schema::Contract>,
    program: Option<&crate::disk::Program>,
    grants: &Grants,
) -> Result<Vec<HostProvider>, Refusal> {
    let Some(contract) = contract else {
        return Ok(Vec::new());
    };
    let providers = Providers::new(program.map_or(&[][..], |p| &p.host_packages[..]));
    let mut selected = Vec::new();
    for interface in contract.interfaces.iter().filter(|i| !i.handle) {
        let name = interface.identity.to_string();
        // The consent index every host asks (`hd_run::Consent`).
        let grant = grants
            .consent
            .package(interface)
            .map_err(|why| why.message(interface))?;
        let identity = &interface.identity;
        let package = providers.package(identity).ok_or_else(|| {
            format!(
                "no selected package manifest provides {name}; run this program in its app package"
            )
        })?;
        let root = program
            .and_then(|p| p.package_directory(package.package))
            .ok_or_else(|| format!("no package directory provides {name}"))?;
        let entry = providers
            .entry(package, &identity.trait_path)
            .ok_or_else(|| format!("{} has no `[host]` entry for {name}", package.manifest))?;
        // A C-only trait has no provider a JavaScript host can load
        // (`cli.host.c.engine`); a `{ c, js }` trait's `js` provider takes
        // the C arguments through the generated glue.
        if let (None, Some(library)) = (&entry.path, &entry.c) {
            return Err(Refusal(
                Some(hd_diag::Code::NativeProviderMissing),
                format!(
                    "{}:{}: {name} has only the C provider `{library}`, which a JavaScript host cannot load; add a `js` provider to its `[host]` entry",
                    package.manifest, entry.line
                ),
            ));
        }
        let Some(file) = &entry.path else {
            return Err(format!(
                "{}:{}: provider for {name} must name a file",
                package.manifest, entry.line
            )
            .into());
        };
        let root = hd_run::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let wanted = root.join(file);
        let path = hd_run::canonicalize(&wanted).map_err(|e| {
            format!(
                "{}:{}: provider `{file}` for {name}: {e}",
                package.manifest, entry.line
            )
        })?;
        if !path.starts_with(&root) || !path.is_file() {
            return Err(format!(
                "{}:{}: provider `{file}` for {name} must be a file inside its declaring package",
                package.manifest, entry.line
            )
            .into());
        }
        selected.push(HostProvider {
            module: interface.module.clone(),
            grant_path: grant.to_owned(),
            path,
        });
    }
    Ok(selected)
}

/// Where a run's package providers come from.
#[derive(Clone, Copy)]
pub(crate) enum ProviderSource<'a> {
    /// The declaring packages of the program, after the root manifest's
    /// consent (`cli.host.c.file`).
    Package(Option<&'a crate::disk::Program>),
    /// An installed command's C libraries, which its loader copied out of
    /// the installation and validated (`cli.install.c-provider-copy`).
    Installed(&'a [CLibrary]),
}

/// The providers of a run on `engine`: JavaScript modules on Node, C
/// libraries on Wasmtime. An installed command has C libraries only, so
/// Node refuses its package host traits (`cli.host.c.engine`). Cost: the
/// selection's, or one pass over the contract's interfaces.
pub(crate) fn select(
    engine: crate::engine::EngineKind,
    contract: Option<&hd_host_abi::schema::Contract>,
    tables: &[hd_host_abi::c::Table],
    source: ProviderSource<'_>,
    grants: &Grants,
) -> Result<(Vec<HostProvider>, Vec<CLibrary>), Refusal> {
    use crate::engine::EngineKind::{Node, Wasmtime};
    match (engine, source) {
        (Node, ProviderSource::Package(program)) => {
            manifest_providers(contract, program, grants).map(|p| (p, Vec::new()))
        }
        (Wasmtime, ProviderSource::Package(program)) => {
            manifest_c_libraries(contract, tables, program, grants).map(|c| (Vec::new(), c))
        }
        (Wasmtime, ProviderSource::Installed(c)) => Ok((Vec::new(), c.to_vec())),
        (Node, ProviderSource::Installed(_)) => {
            match contract.and_then(|c| c.interfaces.iter().find(|i| !i.handle)) {
                None => Ok((Vec::new(), Vec::new())),
                Some(interface) => Err(Refusal(
                    Some(hd_diag::Code::NativeProviderMissing),
                    format!(
                        "the installed command binds {} through a C provider, which a JavaScript host cannot load",
                        interface.identity
                    ),
                )),
            }
        }
    }
}

pub struct NodeModule {
    wasm: Vec<u8>,
}

struct NodeInstance {
    wasm: Vec<u8>,
    host_providers: Vec<HostProvider>,
    /// The program's arguments, after the module's path and its
    /// configuration on Node's command line.
    args: Vec<String>,
    /// What its `Args.program` returns.
    program: String,
    /// Its capability grant, which the host's providers check
    /// (`cli.host.default-profile.granted`).
    grants: Grants,
    /// Its `--time-limit` in milliseconds (`cli.limit.time`), which the
    /// host enforces.
    wall_ms: Option<u64>,
    done: Option<Outcome>,
    trace: Arc<Mutex<Vec<(u32, u32)>>>,
}

impl Engine for NodeEngine {
    type Module = NodeModule;
    fn load(&self, wasm: &[u8], _cache: &dyn CacheStore) -> Result<NodeModule, LoadError> {
        if wasm.get(..4) != Some(b"\0asm") {
            return Err(LoadError::NotHd("not a Wasm module".into()));
        }
        let artifacts =
            hd_driver::host_artifacts(wasm).map_err(|e| LoadError::Engine(e.to_owned()))?;
        // The root interfaces by namespace, once (`Contract::validate` keeps
        // namespaces unique): each provider is one lookup, not a scan.
        let roots: BTreeMap<&str, &Interface> = artifacts
            .as_ref()
            .into_iter()
            .flat_map(|a| &a.contract.interfaces)
            .filter(|i| !i.handle)
            .map(|i| (i.module.as_str(), i))
            .collect();
        let mut registered = std::collections::BTreeSet::new();
        for provider in &self.host_providers {
            let Some(interface) = roots
                .get(provider.module.as_str())
                .filter(|i| i.selectors.contains(&provider.grant_path))
            else {
                return Err(LoadError::Engine(
                    "selected provider names no required package capability".into(),
                ));
            };
            if !registered.insert(&interface.module) {
                return Err(LoadError::Engine(format!(
                    "duplicate provider for {}",
                    interface.identity.trait_path
                )));
            }
        }
        for interface in roots.into_values() {
            if !registered.contains(&interface.module) {
                return Err(LoadError::Engine(format!(
                    "missing package host provider for {}; grant the trait in the app's `[capabilities]` table",
                    interface.identity.trait_path
                )));
            }
        }
        Ok(NodeModule {
            wasm: wasm.to_vec(),
        })
    }
    fn instantiate(
        &self,
        m: &NodeModule,
        host: &HostSetup,
    ) -> Result<Box<dyn Instance>, StartError> {
        Ok(Box::new(NodeInstance {
            wasm: m.wasm.clone(),
            host_providers: self.host_providers.clone(),
            args: host.args.clone(),
            program: host.program.clone(),
            grants: host.grants.clone(),
            wall_ms: host.limits.wall_ms,
            done: None,
            trace: Arc::clone(&self.trace),
        }))
    }
}

/// A scratch directory with the host scripts and the module, removed on
/// drop. Each is unique, so parallel test workers do not share one.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(wasm: &[u8]) -> Result<Self, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hd-run-{}-{n}", std::process::id()));
        let s = Scratch(dir);
        for (name, text) in HOST {
            let path = s.0.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        std::fs::write(s.0.join("main.wasm"), wasm)
            .map_err(|e| format!("{}: {e}", s.0.display()))?;
        if !wasm.is_empty()
            && let Some(artifacts) = hd_driver::host_artifacts(wasm).map_err(str::to_owned)?
        {
            std::fs::write(s.0.join("main.host.mjs"), artifacts.javascript)
                .map_err(|e| format!("{}: {e}", s.0.display()))?;
        }
        Ok(s)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl NodeInstance {
    /// Runs the whole program in one Node process, with our standard
    /// streams, so it reads our input (`ConsoleInput`) and writes as it
    /// goes. Its configuration holds its `Args.program` and its grant.
    /// A host that cannot exit after a time-limit panic, because a worker
    /// thread is blocked in a system call, kills its own process; the
    /// run's status is then in `status.txt`, not in the exit status.
    fn run(&self) -> Outcome {
        let dir = match Scratch::new(&self.wasm) {
            Ok(d) => d,
            Err(e) => return Outcome::Internal(e),
        };
        let config = dir.0.join("config.json");
        let frames = dir.0.join("frames.json");
        let killed = dir.0.join("status.txt");
        #[cfg(unix)]
        let relay = match SignalRelay::new(dir.0.join("signals.bin")) {
            Ok(relay) => relay,
            Err(error) => return Outcome::Internal(error),
        };
        let text = run_config(
            &self.program,
            &self.grants,
            self.wall_ms,
            Some((&frames, &killed)),
            &self.host_providers,
        );
        #[cfg(unix)]
        let text = relay.configure(text);
        #[cfg(unix)]
        let groups = ChildGroups(dir.0.join("groups.bin"));
        #[cfg(unix)]
        let text = groups.configure(text);
        if let Err(e) = std::fs::write(&config, text) {
            return Outcome::Internal(format!("{}: {e}", config.display()));
        }
        let _ = std::io::stdout().flush();
        // cost: one Node process per program run.
        let mut command = node_command();
        command
            .arg(dir.0.join("run.js"))
            .arg(dir.0.join("main.wasm"))
            .arg(&config)
            .args(&self.args);
        // cost: one Node process per program run, O(argv/config bytes) setup.
        let status = crate::node_job::spawn(command, true).and_then(|mut child| {
            #[cfg(unix)]
            {
                relay.attach(&child)?;
                relay.wait(&mut child)
            }
            #[cfg(not(unix))]
            {
                child.wait()
            }
        });
        if let Ok(text) = std::fs::read_to_string(&frames)
            && let Ok(raw) = serde_json::from_str(&text)
            && let Ok(mut trace) = self.trace.lock()
        {
            *trace = raw;
        }
        if let Ok(text) = std::fs::read_to_string(&killed)
            && let Ok(code) = text.trim().parse::<u8>()
        {
            return Outcome::Exit(code);
        }
        #[cfg(unix)]
        if let Some(error) = relay.error() {
            return Outcome::Internal(error);
        }
        match status {
            Ok(s) if s.success() => Outcome::Exit(0),
            // A signal no `Signals` wait took ended Node by its default
            // action (`signals.ts`), and ends `hd` by the same signal
            // (`cli.cancel.kill`), its scratch files removed first.
            Ok(s) if interrupted(s) => {
                // The status a shell reports for the signal, should its
                // default action not end `hd`.
                #[cfg(unix)]
                let code = relay
                    .original(s)
                    .map_or(crate::engine::CANCEL_STATUS, |kind| {
                        u8::try_from(128 + kind.os_number()).unwrap_or(1)
                    });
                #[cfg(not(unix))]
                let code = crate::engine::CANCEL_STATUS;
                #[cfg(unix)]
                groups.kill();
                drop(dir);
                #[cfg(unix)]
                relay.end_as_host(s);
                Outcome::Exit(code)
            }
            Ok(s) => Outcome::Exit(u8::try_from(s.code().unwrap_or(1).clamp(1, 255)).unwrap_or(1)),
            // Nothing ran: name the engine that is missing, which `hd` may
            // have chosen for a package host trait
            // (`cli.host.package.native-cli-no-node`).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Outcome::Internal(format!(
                "the Node engine cannot start: no `node` program is on PATH ({e}); install Node.js {NODE_ENGINE} or later"
            )),
            Err(e) => Outcome::Internal(format!("node: {e}")),
        }
    }
}

/// The file where `hd run`'s Node host records the process groups of the
/// children it starts (`child-groups.ts`): `hd` kills those still live
/// once a signal has ended the host (`cli.cancel.kill.children`), since
/// the host's default action runs no JavaScript. Each record is a 4-byte
/// little-endian process-group ID, negated once its leader is reaped.
#[cfg(unix)]
struct ChildGroups(PathBuf);

#[cfg(unix)]
impl ChildGroups {
    /// `config`, the host's JSON configuration, with the file.
    fn configure(&self, mut config: String) -> String {
        config.pop();
        let _ = write!(
            config,
            ",\"childGroups\":{}}}",
            quote(&self.0.to_string_lossy())
        );
        config
    }

    /// Sends SIGKILL to each recorded group whose leader the host had not
    /// reaped. cost: linear in the records, one read of the file.
    fn kill(&self) {
        let Ok(bytes) = std::fs::read(&self.0) else {
            return;
        };
        for group in live_groups(&bytes) {
            if let Some(group) = rustix::process::Pid::from_raw(group) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
        }
    }
}

/// The groups `records` started and did not end: each started group whose
/// negation does not follow it. A torn last record is ignored.
#[cfg(unix)]
fn live_groups(records: &[u8]) -> Vec<i32> {
    let mut live = hd_base::HashSet::default();
    for &record in records.as_chunks::<4>().0 {
        let group = i32::from_le_bytes(record);
        if group > 0 {
            live.insert(group);
        } else {
            live.remove(&group.wrapping_neg());
        }
    }
    live.into_iter().collect()
}

/// SIGUSR2 only announces new bytes; the queue retains each original kind.
#[cfg(unix)]
pub(crate) const FORWARD: nix::sys::signal::Signal = nix::sys::signal::Signal::SIGUSR2;

#[cfg(unix)]
struct SignalRelay {
    state: std::sync::Arc<std::sync::Mutex<SignalRelayState>>,
    _subscriptions: Vec<hd_run::signals::Subscription>,
    path: PathBuf,
}
#[cfg(unix)]
struct SignalRelayState {
    pid: Option<nix::unistd::Pid>,
    file: std::fs::File,
    last: Option<hd_run::signals::Kind>,
    error: Option<String>,
}
#[cfg(unix)]
impl SignalRelay {
    fn new(path: PathBuf) -> Result<Self, String> {
        use std::sync::{Arc, Mutex, PoisonError};
        let file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
        let state = Arc::new(Mutex::new(SignalRelayState {
            pid: None,
            file,
            last: None,
            error: None,
        }));
        let target = Arc::clone(&state);
        let subscriptions = hd_run::signals::forward(&hd_run::signals::Kind::ALL, move |kind| {
            let mut state = target.lock().unwrap_or_else(PoisonError::into_inner);
            // cost: append only this notification; the child reads new bytes
            // from its offset, never rescanning the signal history.
            if let Err(error) = state.file.write_all(&[kind as u8]) {
                state.error = Some(format!("signal relay: {error}"));
                if let Some(pid) = state.pid {
                    let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL);
                }
                return;
            }
            state.last = Some(kind);
            if let Some(pid) = state.pid {
                let _ = nix::sys::signal::kill(pid, FORWARD);
            }
        })?;
        Ok(Self {
            state,
            _subscriptions: subscriptions,
            path,
        })
    }
    /// `config`, a host configuration's JSON object, with the relay's file
    /// as its `signalFile` (`signals.ts`).
    fn configure(&self, mut config: String) -> String {
        config.pop();
        let _ = write!(
            config,
            ",\"signalFile\":{}}}",
            quote(&self.path.to_string_lossy())
        );
        config
    }
    /// Forwards to `child` from now on, and wakes it for any signal heard
    /// before it started.
    fn attach(&self, child: &std::process::Child) -> std::io::Result<()> {
        let raw = i32::try_from(child.id()).map_err(std::io::Error::other)?;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pid = nix::unistd::Pid::from_raw(raw);
        state.pid = Some(pid);
        if state.last.is_some() {
            let _ = nix::sys::signal::kill(pid, FORWARD);
        }
        Ok(())
    }
    /// Waits for the [attached](Self::attach) `child` to end and reaps it.
    fn wait(
        &self,
        child: &mut crate::node_job::NodeChild,
    ) -> std::io::Result<std::process::ExitStatus> {
        use std::sync::PoisonError;
        // Keep the PID waitable until forwarding is disabled. This prevents a
        // late broker callback from signalling a reused PID after reaping.
        let id = rustix::process::Pid::from_child(child);
        loop {
            match rustix::process::waitid(
                rustix::process::WaitId::Pid(id),
                rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT,
            ) {
                Ok(_) => break,
                Err(rustix::io::Errno::INTR) => {
                    // A signal interrupted the wait; retry without reaping.
                }
                Err(error) => {
                    self.state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .pid = None;
                    return Err(error.into());
                }
            }
        }
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pid = None;
        child.wait()
    }
    fn error(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .error
            .clone()
    }
    /// The portable kind that ended the child: its own signal, or for the
    /// relay's wake, the last kind forwarded.
    fn original(&self, status: std::process::ExitStatus) -> Option<hd_run::signals::Kind> {
        use std::os::unix::process::ExitStatusExt as _;
        status
            .signal()
            .filter(|signal| *signal != FORWARD as i32)
            .and_then(|signal| {
                hd_run::signals::Kind::ALL
                    .into_iter()
                    .find(|kind| kind.os_number() == signal)
            })
            .or_else(|| {
                self.state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .last
            })
    }
    /// A host that an unhandled portable signal ended ends `hd` by the
    /// same kind's default action, as the in-process engine, whose host is
    /// `hd` itself, ends (`cli.cancel.kill`, `cli.cancel.test`). Dropping
    /// the relay first gives the kind back to that default.
    fn end_as_host(self, status: std::process::ExitStatus) {
        if !interrupted(status) {
            return;
        }
        let Some(kind) = self.original(status) else {
            return;
        };
        drop(self);
        if let Ok(signal) = nix::sys::signal::Signal::try_from(kind.os_number()) {
            let _ = nix::sys::signal::raise(signal);
        }
    }
}

/// `hd test`'s Node host hears each signal `hd` hears through the same
/// relay as `hd run`'s (`cli.cancel.test`). Its tests read no terminal, so
/// it keeps its own process group without the foreground: a terminal's
/// Ctrl-C reaches `hd` alone, and the host also listens directly, so a
/// test that signals its own process (`std.process.id`) is heard.
struct TestHost {
    #[cfg(unix)]
    relay: SignalRelay,
}

#[cfg_attr(
    not(unix),
    expect(
        unused_variables,
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "the relay exists on Unix only; elsewhere these keep one signature for both"
    )
)]
impl TestHost {
    fn new(dir: &Path) -> Result<Self, String> {
        Ok(Self {
            #[cfg(unix)]
            relay: SignalRelay::new(dir.join("signals.bin"))?,
        })
    }
    /// `config`, the host's JSON configuration, with the relay's file.
    fn configure(&self, config: String) -> String {
        #[cfg(unix)]
        let config = self.relay.configure(config);
        config
    }
    /// Spawns `command` and attaches the relay to it.
    /// cost: one process per call; callers start one per test command or program.
    fn spawn(&self, command: Command) -> Result<crate::node_job::NodeChild, String> {
        let child = crate::node_job::spawn(command, false).map_err(|e| format!("node: {e}"))?;
        #[cfg(unix)]
        if let Err(error) = self.relay.attach(&child) {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("node: {error}"));
        }
        Ok(child)
    }
    fn wait(
        &self,
        child: &mut crate::node_job::NodeChild,
    ) -> Result<std::process::ExitStatus, String> {
        #[cfg(unix)]
        let status = self.relay.wait(child);
        #[cfg(not(unix))]
        let status = child.wait();
        status.map_err(|e| format!("node: {e}"))
    }
    /// Stops a host that broke its protocol.
    fn kill(&self, child: &mut crate::node_job::NodeChild) {
        let _ = child.kill();
        let _ = self.wait(child);
    }
    /// See [`SignalRelay::end_as_host`].
    fn end(self, status: std::process::ExitStatus) {
        #[cfg(unix)]
        self.relay.end_as_host(status);
        #[cfg(not(unix))]
        let _ = status;
    }
}

/// Whether an unhandled portable signal ended the child: its original
/// kind or the relay wake on Unix, and `STATUS_CONTROL_C_EXIT` on Windows.
fn interrupted(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        status.signal().is_some_and(|signal| {
            signal == FORWARD as i32
                || hd_run::signals::Kind::ALL
                    .into_iter()
                    .any(|kind| kind.os_number() == signal)
        })
    }
    #[cfg(windows)]
    {
        status
            .code()
            .is_some_and(|c| c.cast_unsigned() == 0xC000_013A)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = status;
        false
    }
}

impl Instance for NodeInstance {
    fn init(&mut self) -> Outcome {
        let o = self.run();
        let r = o.clone();
        self.done = Some(o);
        r
    }
    fn poll(&mut self) -> Poll<Outcome> {
        Poll::Ready(self.done.clone().unwrap_or(Outcome::Exit(0)))
    }
    fn wake(&mut self, _: &[u32]) {}
    fn completed(&mut self) -> Vec<u32> {
        Vec::new()
    }
}

/// One finished case, or one row of an `it_each` case, as the test host
/// reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaseRun {
    pub test: u32,
    pub status: i64,
    pub trapped: bool,
    /// A runtime ignored outcome and its reason.
    pub skipped: Option<String>,
    pub stdout: String,
    pub stderr: String,
    pub us: u64,
    /// An `it_each` row: its index and the table's row count
    /// (`std-testing.it-each.name`). A table with no rows is one result
    /// with `rows` 0 and no outcome.
    pub row: Option<(u32, u32)>,
    /// A failed property's input, shrunk when applicable, as `Debug` shows it
    /// (`std-testing.prop.failure-input`).
    pub input: Option<String>,
    /// A shrunk failure's counters (`std-testing.prop.counters`).
    pub shrink: Option<String>,
    pub failure: Option<String>,
    /// A Wasm trap's frames, innermost first: function index and module
    /// byte offset (`crates/hd_wasm/DESIGN.md` §15.9).
    pub frames: Vec<(u32, u32)>,
    /// A trapped run's panic as the host recorded it, which the runner
    /// judges instead of the report on standard error.
    pub panic: Option<Panic>,
    /// The snapshots an update run recorded in this case, in call order
    /// (`cli.test.snapshot.update`).
    pub snapshots: Vec<Recorded>,
    /// A notice for the case's report, such as an ignored regression file
    /// (`std-testing.prop.regression-unsupported`).
    pub notice: Option<String>,
    /// Cases dropped past the property draw limit.
    pub overruns: Option<String>,
}

/// A failing `snapshot` call that an update run recorded instead of
/// failing at: the text `std.testing.snapshot_site` wrote, its site and
/// the text it compared (`crate::snapshot_update::Site::parse`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    pub text: String,
}

/// A panic's category and message as the host recorded them: its report,
/// `panic: CATEGORY: MESSAGE`, without parsing the text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Panic {
    pub category: String,
    pub message: String,
}

impl CaseRun {
    /// Whether this is the case's last result: a case's only one, or its
    /// table's last row.
    #[must_use]
    pub fn last(&self) -> bool {
        self.row.is_none_or(|(row, rows)| row + 1 >= rows)
    }
}

/// One case as the test host runs it: the numbers `i` and `j` it passes
/// to the exports `hd.test(i, ctx)` and `hd.test.init(j)`, its own
/// temporary directory (`cli.test.env.temp-dir`), which the host makes on
/// the case's first `temp_dir` call, the base seed of a property test case
/// (`cli.test.seed`), and the case's grant.
pub struct HostCase {
    pub test: u32,
    pub init: u32,
    /// The registration function: `it`, `it_each`, `it_prop` or
    /// `it_prop_with`. Only an `it_each` case runs rows.
    pub kind: String,
    /// The panic category the case expects, which a property's failure
    /// passes with, unshrunk and unsaved (`std-testing.prop.expect-panic`).
    pub expect_panic: Option<String>,
    /// The program's frame classes (`LineTable::classes`), which a
    /// property failure's origin reads (`std-testing.prop.origin`).
    pub frames: std::sync::Arc<str>,
    pub temp_dir: PathBuf,
    pub seed: Option<i64>,
    /// `hd test --shrink-fresh` (`cli.test.shrink-fresh`).
    pub shrink_fresh: bool,
    pub grants: Grants,
    /// What its `Args.program` returns: an integration test case's or a
    /// doc test's file relative to the package directory
    /// (`cli.test.env.args.program`); empty for a unit test.
    pub program: String,
    pub snapshot: Snapshot,
}

/// Where a case's snapshot files are (`std-testing.snapshot-file.path`):
/// `<root>/<folder>/<slug>-<n>.snap`, and whether this is an update run,
/// which records them (`std-testing.snapshot-file.missing`).
pub struct Snapshot {
    pub root: PathBuf,
    /// `__snapshots__/<module>`, as a message shows it.
    pub folder: String,
    /// `__regressions__/<module>`, where a property case keeps its file
    /// `<slug>` (`std-testing.prop.regression-file`).
    pub regressions: String,
    pub slug: String,
    pub update: bool,
}

/// What the cases of one test program share (Test Environments): an
/// integration test's or a doc test's working directory, the package
/// directory (`cli.test.env.cwd`). Every case's program arguments are
/// empty (`cli.test.env.args`) and its standard input is closed
/// (`cli.test.env.stdin`); its `Args.program` is its own
/// ([`HostCase::program`]).
pub struct TestEnv<'a> {
    pub cwd: Option<&'a Path>,
    /// The programs its `Process` provider starts by name, an integration
    /// test's or a doc test's (`cli.test.process`).
    pub programs: Option<&'a Programs>,
    /// The `--time-limit` in milliseconds that each case gets on its own
    /// (`cli.limit.test`).
    pub wall_ms: Option<u64>,
    /// The property engine's module (`std.testing.engine`), when a
    /// property case runs.
    pub engine: Option<&'a [u8]>,
}

/// The test host's configuration: the program's shared environment, with
/// `node`, the oldest Node the host runs on, then each case's.
fn host_config(env: &TestEnv<'_>, cases: &[HostCase], node: &str, engine: Option<&Path>) -> String {
    let programs = env.programs.map_or("null", |p| p.json.as_str());
    let engine = engine.map_or(String::new(), |path| {
        format!("\"engine\":{},", quote(&path.to_string_lossy()))
    });
    let launcher = process_launcher();
    let limit = env
        .wall_ms
        .map_or(String::new(), |ms| format!("\"timeLimitMs\":{ms},"));
    let frames = cases.first().map_or("", |c| &c.frames);
    let mut out = format!(
        "{{\"program\":{},\"args\":[],\"node\":{},{limit}{engine}\"programs\":{programs}{launcher},\"frames\":{},\"cases\":[",
        quote(cases.first().map_or("", |c| &c.program)),
        quote(node),
        quote(frames)
    );
    for (i, c) in cases.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let seed = c.seed.map_or_else(|| "null".to_owned(), |s| s.to_string());
        let s = &c.snapshot;
        // A property case's regression file (`std-testing.prop.regression-file`).
        let regression = if c.seed.is_some() {
            let shown = format!("{}/{}", s.regressions, s.slug);
            format!(
                "{{\"file\":{},\"shown\":{}}}",
                quote(&s.root.join(&shown).to_string_lossy()),
                quote(&shown)
            )
        } else {
            "null".to_owned()
        };
        // `--shrink-fresh` (`cli.test.shrink-fresh`), only when given.
        let fresh = if c.shrink_fresh {
            ",\"shrinkFresh\":true"
        } else {
            ""
        };
        let _ = write!(
            out,
            "{{\"test\":{},\"init\":{},\"kind\":{},\"expectPanic\":{},\"tempDir\":{},\"seed\":{seed},\"grants\":{},\"program\":{},\"snapshot\":{{\"dir\":{},\"shown\":{},\"slug\":{},\"update\":{}}},\"regression\":{regression}{fresh}}}",
            c.test,
            c.init,
            quote(&c.kind),
            c.expect_panic
                .as_deref()
                .map_or_else(|| "null".to_owned(), quote),
            quote(&c.temp_dir.to_string_lossy()),
            grants_json(&c.grants),
            quote(&c.program),
            quote(&s.root.join(&s.folder).to_string_lossy()),
            quote(&s.folder),
            quote(&s.slug),
            s.update
        );
    }
    out.push_str("]}");
    out
}

/// The package's executables and tasks as the test runner's `Process`
/// provider starts them (`cli.test.process`, `.process.tasks`): each built
/// module, with the run host and a configuration of its `Args.program` and
/// grant, in a scratch directory that lives as long as this value.
pub struct Programs {
    _dirs: Vec<Scratch>,
    json: String,
    #[cfg(feature = "wasmtime")]
    commands: Vec<(String, Vec<String>)>,
}

impl Programs {
    /// `list` holds each program's name, module and grant; each runs with
    /// `cwd`, the package directory, as its working directory
    /// (`cli.test.process.cwd`).
    pub(crate) fn new(list: &[crate::engine::TestProgram], cwd: &Path) -> Result<Programs, String> {
        let mut dirs = Vec::with_capacity(list.len());
        let mut json = String::from("{");
        #[cfg(feature = "wasmtime")]
        let mut commands = Vec::with_capacity(list.len());
        for (i, child) in list.iter().enumerate() {
            let crate::engine::TestProgram {
                name,
                wasm,
                grants,
                providers,
                ..
            } = child;
            // Each contract needs its own generated main.host.mjs beside
            // the runner, as an ordinary Node program does.
            let dir = Scratch::new(wasm)?;
            let module = dir.0.join("main.wasm");
            let config = dir.0.join(format!("program-{i}.json"));
            std::fs::write(&config, run_config(name, grants, None, None, providers))
                .map_err(|e| format!("{}: {e}", config.display()))?;
            #[cfg(feature = "wasmtime")]
            commands.push((
                name.clone(),
                vec![
                    dir.0.join("run.js").to_string_lossy().into_owned(),
                    module.to_string_lossy().into_owned(),
                    config.to_string_lossy().into_owned(),
                ],
            ));
            if i > 0 {
                json.push(',');
            }
            let _ = write!(
                json,
                "{}:{{\"host\":{},\"wasm\":{},\"config\":{},\"cwd\":{}}}",
                quote(name),
                quote(&dir.0.join("run.js").to_string_lossy()),
                quote(&module.to_string_lossy()),
                quote(&config.to_string_lossy()),
                quote(&cwd.to_string_lossy())
            );
            dirs.push(dir);
        }
        json.push('}');
        Ok(Programs {
            _dirs: dirs,
            json,
            #[cfg(feature = "wasmtime")]
            commands,
        })
    }

    #[cfg(feature = "wasmtime")]
    pub(crate) fn commands(&self) -> &[(String, Vec<String>)] {
        &self.commands
    }
}

/// Node process groups and Jobs receive the launcher explicitly; the standalone
/// JS host never searches PATH or compiler caches for one.
fn process_launcher() -> String {
    #[cfg(any(unix, windows))]
    if let Ok(executable) = std::env::current_exe() {
        return format!(
            ",\"processLauncher\":{}",
            quote(&executable.to_string_lossy())
        );
    }
    String::new()
}

/// The run host's configuration (`run.ts`): the program's `Args.program`,
/// its grant, its time limit in milliseconds, and, for `hd run`, the files
/// where it writes the frames of a trap and the status of a run whose
/// process it kills.
fn run_config(
    program: &str,
    grants: &Grants,
    wall_ms: Option<u64>,
    files: Option<(&Path, &Path)>,
    providers: &[HostProvider],
) -> String {
    let launcher = process_launcher();
    let limit = wall_ms.map_or(String::new(), |ms| format!(",\"timeLimitMs\":{ms}"));
    let files = files.map_or(String::new(), |(frames, status)| {
        format!(
            ",\"framesFile\":{},\"statusFile\":{}",
            quote(&frames.to_string_lossy()),
            quote(&status.to_string_lossy())
        )
    });
    let mut text = format!(
        "{{\"program\":{},\"grants\":{}{limit}{files}{launcher}}}",
        quote(program),
        grants_json(grants)
    );
    if !providers.is_empty() {
        text.pop();
        text.push_str(",\"hostProviders\":[");
        for (n, r) in providers.iter().enumerate() {
            if n != 0 {
                text.push(',');
            }
            let _ = write!(
                text,
                "{{\"module\":{},\"grantPath\":{},\"path\":{}}}",
                quote(&r.module),
                quote(&r.grant_path),
                quote(&r.path.to_string_lossy())
            );
        }
        text.push_str("]}");
    }
    text
}

/// A grant as the JS host reads it: each trait with a limit, as `false`
/// for a total deny or the list of its entries; a trait it leaves out has
/// no limit (`cli.cap.order.default`).
fn grants_json(g: &Grants) -> String {
    let mut out = String::from("{");
    for (i, (key, limit)) in g.limits().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&quote(key));
        out.push(':');
        match limit {
            Limit::Deny => out.push_str("false"),
            Limit::Entries(list) => {
                let items: Vec<String> = list.iter().map(|e| quote(e)).collect();
                let _ = write!(out, "[{}]", items.join(","));
            }
        }
    }
    out.push('}');
    out
}

/// The Node every host process starts: `node` from PATH; in `hd_command`'s own
/// unit tests, the version `.node-version` pins, so an older PATH Node
/// fails them once at setup (`hd_testkit::node`, #2059).
/// V8's stack in KiB for the program's Wasm on Node's main thread: 16 MiB,
/// as wasmtime's `max_wasm_stack` and a worker thread's (`host/run-support.ts`
/// `PROGRAM_STACK`, #2396). V8 trusts the flag, so the thread must be larger:
/// [`node_command`] raises the stack limit Node's process starts with to
/// twice this, and passes the flag only when it could.
const NODE_STACK_KIB: u64 = 16 << 10;

/// `node` with the program's stack ([`NODE_STACK_KIB`]).
pub(crate) fn node_command() -> Command {
    // cost: one getrlimit and at most one setrlimit per `hd` process.
    let mut command = Command::new(node_program());
    // A host must never inherit ownership of its caller's process group.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    if node_stack_raised() {
        command.arg(format!("--stack-size={NODE_STACK_KIB}"));
    }
    command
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

pub(crate) fn node_program() -> &'static std::ffi::OsStr {
    #[cfg(test)]
    {
        hd_testkit::node::binary().as_os_str()
    }
    #[cfg(not(test))]
    {
        std::ffi::OsStr::new("node")
    }
}

/// The test host's exit status when `node` is older than [`NODE_ENGINE`]
/// (`host/test.ts`).
const OLD_NODE: i32 = 78;

/// Runs `cases` of a test program in one Node process, each in a fresh
/// instance, and hands each result to `done` as it ends.
pub fn run_cases(
    wasm: &[u8],
    env: &TestEnv<'_>,
    cases: &[HostCase],
    done: &mut dyn FnMut(CaseRun),
) -> Result<(), String> {
    run_host(wasm, env, cases, done, NODE_ENGINE)
}

/// One module and its isolated case environments in a Node command batch.
pub(crate) struct BatchProgram<'a> {
    pub program: usize,
    pub wasm: &'a [u8],
    pub env: TestEnv<'a>,
    pub cases: &'a [HostCase],
}

/// One host process for the command; its workers share each compiled module.
/// The package directory is common to integration/doc tests; unit tests have
/// no host provider (`cli.test.env.cwd`). Each result lookup is a hash lookup,
/// after indexing each case once, rather than scanning all tests per result.
pub(crate) fn run_batch(
    programs: &[BatchProgram<'_>],
    jobs: usize,
    cwd: &Path,
    done: &mut dyn FnMut(usize, usize, CaseRun),
) -> Result<(), String> {
    let dir = Scratch::new(&[])?;
    let mut manifest = format!(
        "{{\"node\":{},\"jobs\":{},\"programs\":[",
        quote(NODE_ENGINE),
        jobs.max(1)
    );
    let mut tests = Vec::with_capacity(programs.len());
    // The property engine's module, written once for the batch.
    let engine = match programs.iter().find_map(|p| p.env.engine) {
        Some(bytes) => {
            let path = dir.0.join("engine.wasm");
            std::fs::write(&path, bytes).map_err(|error| format!("{}: {error}", path.display()))?;
            Some(path)
        }
        None => None,
    };
    for (index, program) in programs.iter().enumerate() {
        let wasm = dir.0.join(format!("program-{index}.wasm"));
        let config = dir.0.join(format!("program-{index}.json"));
        std::fs::write(&wasm, program.wasm)
            .map_err(|error| format!("{}: {error}", wasm.display()))?;
        std::fs::write(
            &config,
            host_config(
                &program.env,
                program.cases,
                NODE_ENGINE,
                engine.as_deref().filter(|_| program.env.engine.is_some()),
            ),
        )
        .map_err(|error| format!("{}: {error}", config.display()))?;
        if index > 0 {
            manifest.push(',');
        }
        let _ = write!(
            manifest,
            "{{\"wasm\":{},\"config\":{}}}",
            quote(&wasm.to_string_lossy()),
            quote(&config.to_string_lossy())
        );
        tests.push((
            program.program,
            program.cases.iter().map(|case| case.test).collect(),
        ));
    }
    manifest.push_str("]}");
    let host = TestHost::new(&dir.0)?;
    let config = dir.0.join("batch.json");
    std::fs::write(&config, host.configure(manifest))
        .map_err(|error| format!("{}: {error}", config.display()))?;
    // cost: one Node process per hd test command, shared by all programs;
    // compiled module storage is linear in the command's module bytes.
    let mut command = node_command();
    command
        .arg(dir.0.join("test.js"))
        .arg("--batch")
        .arg(config)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // cost: one Node process for this run/batch, O(argv/config bytes) setup.
    let mut child = host.spawn(command)?;
    let stdout = child.stdout.take().ok_or("node: no standard output")?;
    let stderr = child.stderr.take().ok_or("node: no standard error")?;
    std::thread::scope(|scope| {
        // Drain diagnostics concurrently so a full stderr pipe cannot block
        // the host before it closes stdout.
        // cost: one drain thread per Node process, reading diagnostic bytes once.
        let diagnostics = scope.spawn(move || std::io::read_to_string(stderr));
        let read = read_batch_results(BufReader::new(stdout), &tests, done);
        if read.is_err() {
            let _ = child.kill();
        }
        let status = host.wait(&mut child)?;
        host.end(status);
        let stderr = diagnostics
            .join()
            .map_err(|_| "node: diagnostic reader failed".to_owned())?
            .map_err(|error| format!("node: {error}"))?;
        if status.code() == Some(OLD_NODE) {
            return Err(format!("node: {}", stderr.trim()));
        }
        let seen = read?;
        let expected: usize = programs.iter().map(|program| program.cases.len()).sum();
        if seen != expected {
            let reason = if stderr.trim().is_empty() {
                status.to_string()
            } else {
                stderr.trim().to_owned()
            };
            return Err(format!(
                "node: the test host stopped after {seen} of {expected} cases: {reason}"
            ));
        }
        Ok(())
    })
}

/// Index once; one lookup and constant bookkeeping per result, including rows.
fn read_batch_results(
    input: impl BufRead,
    tests: &[(usize, Vec<u32>)],
    done: &mut dyn FnMut(usize, usize, CaseRun),
) -> Result<usize, String> {
    let mut index = hd_base::HashMap::default();
    for (program, (_, cases)) in tests.iter().enumerate() {
        for (position, &test) in cases.iter().enumerate() {
            if index.insert((program, test), (position, false)).is_some() {
                return Err("node: duplicate case in a test batch".to_owned());
            }
        }
    }
    let mut seen = 0;
    for line in input.lines() {
        let line = line.map_err(|error| format!("node: {error}"))?;
        let (program, result) = line
            .split_once('\t')
            .ok_or_else(|| format!("node: unreadable batch result `{line}`"))?;
        let program: usize = program
            .parse()
            .map_err(|_| format!("node: unreadable batch program `{program}`"))?;
        let result =
            parse_case(result).ok_or_else(|| format!("node: unreadable batch result `{line}`"))?;
        let Some((position, ended)) = index.get_mut(&(program, result.test)) else {
            return Err(format!(
                "node: a result of a case the batch was not given `{line}`"
            ));
        };
        if *ended {
            return Err(format!(
                "node: the batch reported a case again after it ended `{line}`"
            ));
        }
        if result.last() {
            *ended = true;
            seen += 1;
        }
        done(tests[program].0, *position, result);
    }
    Ok(seen)
}

/// [`run_cases`] on a host that refuses a Node older than `node`.
fn run_host(
    wasm: &[u8],
    env: &TestEnv<'_>,
    cases: &[HostCase],
    done: &mut dyn FnMut(CaseRun),
    node: &str,
) -> Result<(), String> {
    let dir = Scratch::new(wasm)?;
    let config = dir.0.join("config.json");
    let engine = match env.engine {
        Some(bytes) => {
            let path = dir.0.join("engine.wasm");
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            Some(path)
        }
        None => None,
    };
    let host = TestHost::new(&dir.0)?;
    std::fs::write(
        &config,
        host.configure(host_config(env, cases, node, engine.as_deref())),
    )
    .map_err(|e| format!("{}: {e}", config.display()))?;
    // cost: one Node process per test program, which runs its cases.
    let mut command = node_command();
    command
        .arg(dir.0.join("test.js"))
        .arg(dir.0.join("main.wasm"))
        .arg(&config);
    if let Some(cwd) = env.cwd {
        command.current_dir(cwd);
    }
    // cost: the one Node process of this test program.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // cost: one Node process for this run/batch, O(argv/config bytes) setup.
    let mut child = host.spawn(command)?;
    let stdout = child.stdout.take().ok_or("node: no standard output")?;
    let tests: Vec<u32> = cases.iter().map(|c| c.test).collect();
    let read = read_results(BufReader::new(stdout), &tests, done);
    let seen = match read {
        Ok(seen) => seen,
        Err(e) => {
            // The host broke its protocol; it has nothing more to say.
            host.kill(&mut child);
            return Err(e);
        }
    };
    // Standard output has ended, so the host is writing only diagnostics.
    let mut stderr = Vec::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = std::io::Read::read_to_end(&mut pipe, &mut stderr);
    }
    let stderr = String::from_utf8_lossy(&stderr);
    let status = host.wait(&mut child)?;
    host.end(status);
    // A Node older than package.json's `engines.node` ran no case, and
    // its host says why (`host/test.ts`).
    if status.code() == Some(OLD_NODE) {
        return Err(format!("node: {}", stderr.trim()));
    }
    if seen != cases.len() {
        let reason = match stderr.trim() {
            "" => status.to_string(),
            text => text.to_owned(),
        };
        return Err(format!(
            "node: the test host stopped after {seen} of {} cases: {reason}",
            cases.len()
        ));
    }
    Ok(())
}

/// Reads the test host's result lines for the cases `tests` (their test
/// export indices), hands each result to `done`, and returns how many
/// cases ended. A case ends once, with its only result or its table's
/// last row; a result after that, or of a case the host was not given,
/// is an error.
fn read_results(
    input: impl BufRead,
    tests: &[u32],
    done: &mut dyn FnMut(CaseRun),
) -> Result<usize, String> {
    let mut ended = vec![false; tests.len()];
    let mut seen = 0;
    for line in input.lines() {
        let line = line.map_err(|e| format!("node: {e}"))?;
        let r = parse_case(&line).ok_or_else(|| format!("node: unreadable result `{line}`"))?;
        let at = tests.iter().position(|t| *t == r.test).ok_or_else(|| {
            format!("node: a result of a case the test host was not given `{line}`")
        })?;
        if ended[at] {
            return Err(format!(
                "node: the test host reported a case again after it ended `{line}`"
            ));
        }
        if r.last() {
            ended[at] = true;
            seen += 1;
        }
        done(r);
    }
    Ok(seen)
}

/// Reads one flat JSON object of the test host.
fn parse_case(line: &str) -> Option<CaseRun> {
    let Value::Object(fields) = serde_json::from_str(line).ok()? else {
        return None;
    };
    let mut r = CaseRun::default();
    for (key, v) in fields {
        let text = || v.as_str().map(str::to_owned);
        let num = || v.as_u64();
        match key.as_str() {
            "stdout" => r.stdout = text()?,
            "stderr" => r.stderr = text()?,
            "input" => r.input = text(),
            "shrink" => r.shrink = text(),
            "failure" => r.failure = text(),
            "notice" => r.notice = text(),
            "overruns" => r.overruns = text(),
            "skipped" => r.skipped = text(),
            "updates" => {
                r.snapshots = text()?
                    .split('\n')
                    .map(|l| {
                        Some(Recorded {
                            text: serde_json::from_str(l).ok()?,
                        })
                    })
                    .collect::<Option<_>>()?;
            }
            "category" => r.panic.get_or_insert_with(Panic::default).category = text()?,
            "message" => r.panic.get_or_insert_with(Panic::default).message = text()?,
            "frames" => r.frames = serde_json::from_value(v).ok()?,
            "test" => r.test = num()?.try_into().ok()?,
            "status" => r.status = v.as_i64()?,
            "trapped" => r.trapped = v.as_bool()?,
            "us" => r.us = num()?,
            "row" => r.row = Some((num()?.try_into().ok()?, r.row.map_or(0, |x| x.1))),
            "rows" => r.row = Some((r.row.map_or(0, |x| x.0), num()?.try_into().ok()?)),
            _ => {}
        }
    }
    Some(r)
}

#[cfg(test)]
mod tests {

    /// A group is live from its record to its negation; a reaped group
    /// that a reused ID starts again is live again, and a torn record is
    /// left out.
    #[cfg(unix)]
    #[test]
    fn child_group_records_leave_the_unreaped_groups() {
        let records: Vec<u8> = [7, 9, -7, 11, -11, 7]
            .iter()
            .flat_map(|g: &i32| g.to_le_bytes())
            .chain([1, 2])
            .collect();
        let mut live = super::live_groups(&records);
        hd_base::SliceSort::sort_stable(&mut live[..]);
        assert_eq!(live, [7, 9]);
    }

    #[cfg(unix)]
    #[test]
    fn node_hosts_own_their_process_groups() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
        const GUARD: &str = "HD_NODE_GROUP_TEST_GUARD";
        if std::env::var_os(GUARD).is_some() {
            for mut node in [super::node_command(), hd_testkit::node::command()] {
                let mut child = node
                    .args([
                        "-e",
                        "require('node:fs').readFileSync(0); process.kill(0, 'SIGKILL')",
                    ])
                    .stdin(std::process::Stdio::piped())
                    // cost: one child for each of two fixed constructors.
                    .spawn()?;
                let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id())?);
                let group = nix::unistd::getpgid(Some(pid))?;
                if group != pid {
                    child.kill()?;
                    child.wait()?;
                }
                assert_eq!(group, pid, "Node did not create its own process group");
                drop(child.stdin.take());
                assert_eq!(child.wait()?.signal(), Some(9));
            }
            println!("Node host caller survived");
        } else {
            // The disposable outer group contains a regression too: a
            // broken Node constructor kills this child, never our harness.
            // cost: one disposable test process, running one named test.
            let output = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "node::tests::node_hosts_own_their_process_groups",
                    "--nocapture",
                ])
                .env(GUARD, "1")
                .process_group(0)
                .output()?;
            assert!(
                output.status.success(),
                "a Node host did not preserve its caller: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8(output.stdout)?.contains("Node host caller survived"));
        }
        Ok(())
    }
    use super::read_batch_results;
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};

    use hd_run::{Grants, Limit};

    use super::{
        HOST, HostCase, Snapshot, TestEnv, host_config, parse_case, process_launcher, read_results,
        run_host,
    };

    /// The embedded host is plain JavaScript (#1697): its entry points are
    /// shipped, and no shipped module names a relative `.ts` module, which
    /// Node would strip on every run.
    #[test]
    fn ships_the_host_as_javascript() {
        let names: Vec<&str> = HOST.iter().map(|(name, _)| *name).collect();
        for entry in ["run.js", "test.js", "node.js", "package.json"] {
            assert!(names.contains(&entry), "{entry} is not shipped: {names:?}");
        }
        for (name, text) in HOST {
            assert!(
                Path::new(name).extension().is_some_and(|e| e == "js") || *name == "package.json",
                "{name} is not JavaScript"
            );
            for quote in ['"', '\''] {
                let suffix = format!(".ts{quote}");
                for (end, _) in text.match_indices(suffix.as_str()) {
                    let start = text[..end].rfind(quote).map_or(0, |i| i + 1);
                    let literal = &text[start..end];
                    assert!(
                        !literal.starts_with("./") && !literal.starts_with("../"),
                        "{name} names {literal}.ts"
                    );
                }
            }
        }
    }

    /// Each case ends once (#161): the host's stream that once reported a
    /// time-limit cut twice is an error, never `2 of 1 cases`.
    #[test]
    fn counts_each_case_once() {
        let cut = r#"{"test":3,"status":3,"trapped":true,"stdout":"","stderr":"","us":550000}"#;
        let rows = [
            r#"{"test":5,"row":0,"rows":2,"status":0,"trapped":false,"stdout":"","stderr":"","us":1}"#,
            r#"{"test":5,"row":1,"rows":2,"status":0,"trapped":false,"stdout":"","stderr":"","us":1}"#,
        ];
        let mut got = Vec::new();
        let input = format!("{cut}\n{}\n{}\n", rows[0], rows[1]);
        let seen = read_results(input.as_bytes(), &[3, 5, 7], &mut |r| got.push(r.test));
        assert_eq!(seen, Ok(2));
        assert_eq!(got, [3, 5, 5]);

        let twice = format!("{cut}\n{cut}\n");
        let mut got = Vec::new();
        let seen = read_results(twice.as_bytes(), &[3], &mut |r| got.push(r.test));
        assert_eq!(
            seen,
            Err(format!(
                "node: the test host reported a case again after it ended `{cut}`"
            ))
        );
        assert_eq!(got, [3]);

        let stranger = read_results(cut.as_bytes(), &[4], &mut |_| {});
        assert!(stranger.is_err());
    }

    #[test]
    fn routes_batch_results_without_cross_program_case_collisions() {
        let tests = [(4, vec![3, 5]), (9, vec![3])];
        let row = |program, test, extra: &str| {
            format!(
                "{program}\t{{\"test\":{test},\"status\":0,\"trapped\":false,\"stdout\":\"\",\"stderr\":\"\",\"us\":1{extra}}}\n"
            )
        };
        let input = [
            row(1, 3, ""),
            row(0, 5, ",\"row\":0,\"rows\":2"),
            row(0, 3, ""),
            row(0, 5, ",\"row\":1,\"rows\":2"),
        ]
        .concat();
        let mut got = Vec::new();
        let seen = read_batch_results(input.as_bytes(), &tests, &mut |program, position, case| {
            got.push((program, position, case.test));
        });
        assert_eq!(seen, Ok(3));
        assert_eq!(got, [(9, 0, 3), (4, 1, 5), (4, 0, 3), (4, 1, 5)]);
        for invalid in [
            row(2, 3, ""),
            row(0, 7, ""),
            [row(0, 3, ""), row(0, 3, "")].concat(),
            "bad\n".to_owned(),
        ] {
            assert!(read_batch_results(invalid.as_bytes(), &tests, &mut |_, _, _| {}).is_err());
        }
        assert!(read_batch_results("".as_bytes(), &[(0, vec![3, 3])], &mut |_, _, _| {}).is_err());
    }

    #[test]
    fn batch_results_index_cases_once_at_width_1000_and_10000() {
        for count in [1000u32, 10000] {
            let tests = [(7, (0..count).collect())];
            let mut input = String::new();
            for test in (0..count).rev() {
                let _ = writeln!(
                    input,
                    "0\t{{\"test\":{test},\"status\":0,\"trapped\":false,\"stdout\":\"\",\"stderr\":\"\",\"us\":1}}"
                );
            }
            let mut results = 0;
            let seen =
                read_batch_results(input.as_bytes(), &tests, &mut |program, position, case| {
                    assert_eq!(program, 7);
                    assert_eq!(position, case.test as usize);
                    results += 1;
                });
            assert_eq!(seen, Ok(count as usize));
            assert_eq!(results, count);
        }
    }

    /// The host refuses a Node older than the one it names before it
    /// compiles the program (#2049), and `hd test` reports its message
    /// alone; a newer Node goes on, to no case here.
    #[test]
    fn refuses_an_older_node() {
        let env = TestEnv {
            cwd: None,
            programs: None,
            wall_ms: None,
            engine: None,
        };
        let run = |node: &str| run_host(b"\0asm\x01\0\0\0", &env, &[], &mut |_| {}, node);
        let refused = run("999.0.0").unwrap_err();
        assert!(
            refused.starts_with("node: hd test runs on Node 999.0.0 or newer, and `node` is "),
            "{refused}"
        );
        assert_eq!(run("1.0.0"), Ok(()));
    }

    #[test]
    fn writes_the_host_config() {
        let cases = [HostCase {
            test: 2,
            init: 1,
            kind: "it_prop".into(),
            expect_panic: Some("explicit-panic".into()),
            frames: "hsu".into(),
            temp_dir: PathBuf::from("/tmp/hd-test-1-0/4"),
            seed: Some(9),
            shrink_fresh: false,
            grants: Grants::with_limits(vec![
                ("Console".into(), Limit::Deny),
                ("FsWrite".into(), Limit::Entries(vec!["/tmp/a\"b".into()])),
            ]),
            program: "tests/report.hd".into(),
            snapshot: Snapshot {
                root: PathBuf::from("/pkg"),
                folder: "__snapshots__/tests.report".into(),
                regressions: "__regressions__/tests.report".into(),
                slug: "sums-prices".into(),
                update: false,
            },
        }];
        let env = TestEnv {
            cwd: Some(Path::new("/pkg")),
            programs: None,
            wall_ms: Some(300),
            engine: None,
        };
        // `Path::join` writes the platform separator after the root, so
        // Windows has `/pkg\__snapshots__` (JSON-escaped below).
        let sep = if cfg!(windows) { r"\\" } else { "/" };
        let launcher = process_launcher();
        assert_eq!(
            host_config(&env, &cases, "26.13.1", None),
            format!(
                r#"{{"program":"tests/report.hd","args":[],"node":"26.13.1","timeLimitMs":300,"programs":null{launcher},"frames":"hsu","cases":[{{"test":2,"init":1,"kind":"it_prop","expectPanic":"explicit-panic","tempDir":"/tmp/hd-test-1-0/4","seed":9,"grants":{{"Console":false,"FsWrite":["/tmp/a\"b"]}},"program":"tests/report.hd","snapshot":{{"dir":"/pkg{sep}__snapshots__/tests.report","shown":"__snapshots__/tests.report","slug":"sums-prices","update":false}},"regression":{{"file":"/pkg{sep}__regressions__/tests.report/sums-prices","shown":"__regressions__/tests.report/sums-prices"}}}}]}}"#
            )
        );
    }

    #[test]
    fn reads_a_case_line() {
        let r = parse_case(
            r#"{"test":2,"status":3,"trapped":true,"stdout":"a\"b\n","stderr":"xé😀","us":15}"#,
        )
        .expect("parses");
        assert_eq!(r.test, 2);
        assert_eq!(r.status, 3);
        assert!(r.trapped);
        assert_eq!(r.stdout, "a\"b\n");
        assert_eq!(r.stderr, "x\u{e9}\u{1f600}");
        assert_eq!(r.us, 15);
        assert!(r.last());
        let row = parse_case(
            r#"{"test":2,"row":1,"rows":3,"status":0,"trapped":false,"stdout":"","stderr":"","us":1}"#,
        )
        .expect("parses");
        assert_eq!(row.row, Some((1, 3)));
        assert!(!row.last());
        let failed = parse_case(
            r#"{"test":4,"status":3,"trapped":true,"stdout":"","stderr":"","us":1,"input":"Point { x: 50 }"}"#,
        )
        .expect("parses");
        assert_eq!(failed.input.as_deref(), Some("Point { x: 50 }"));
        let empty = parse_case(r#"{"test":2,"row":0,"rows":0}"#).expect("parses");
        assert!(empty.last());
        let trapped = parse_case(
            r#"{"test":1,"status":3,"trapped":true,"stdout":"","stderr":"","us":1,"frames":[[12,4096],[7,300]]}"#,
        )
        .expect("parses");
        assert_eq!(trapped.frames, [(12, 4096), (7, 300)]);
        assert_eq!(trapped.us, 1);
        assert_eq!(trapped.panic, None);
        let panicked = parse_case(
            r#"{"test":1,"status":3,"trapped":true,"stdout":"","stderr":"panic: explicit-panic: x\npanic: integer-overflow: y\n","us":1,"category":"explicit-panic","message":"x\npanic: integer-overflow: y"}"#,
        )
        .expect("parses");
        let panic = panicked.panic.expect("a panic");
        assert_eq!(panic.category, "explicit-panic");
        assert_eq!(panic.message, "x\npanic: integer-overflow: y");
    }

    #[test]
    fn promise_package_hosts_complete_inside_block_on_in_every_pipeline()
    -> Result<(), Box<dyn std::error::Error>> {
        use hd_driver::{BuildProfile, EngineTarget, OptLevel};
        let fixture = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../spec/conformance/cli/host-binding-block-on-promise"
        ));
        let scratch = hd_testkit::Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "block-on-package-promises",
        );
        for name in ["hd.toml", "src/main.hd", "provider.ts"] {
            let path = scratch.join(name);
            std::fs::create_dir_all(path.parent().ok_or("fixture parent")?)?;
            std::fs::copy(fixture.join(name), path)?;
        }
        let program = crate::disk::load_package(scratch.path(), "src/main.hd")?;
        let store = hd_cache::DeferredStore::new(crate::disk_store());
        let clock = crate::Wall(std::time::Instant::now());
        let host = hd_driver::Host {
            clock: &clock,
            executor: crate::executor(),
            ..hd_testkit::serial_host(&program.sources, &store)
        };
        for (profile, level, checked) in [
            (BuildProfile::Checked, OptLevel::Dev, false),
            (BuildProfile::Checked, OptLevel::Optimized, true),
            (BuildProfile::Release, OptLevel::Optimized, false),
        ] {
            let packages = hd_driver::Packages {
                build_profile: profile,
                target: EngineTarget::V8,
                level,
                checked,
                report: checked,
                verify_own: true,
                ..program.packages()
            };
            let mut reporter = crate::Reporter::stderr(false);
            let out = hd_driver::build_packages(
                &host,
                &program.package,
                &packages,
                &hd_driver::Goal::Program {
                    entry: program.entry.clone(),
                },
            );
            assert!(!reporter.diags(&crate::report::from_output(&out, None)));
            let built = crate::Compiled {
                wasm: out.wasm.ok_or("compiled fixture")?,
                native: None,
                frames: None,
                stored: None,
            };
            let code = crate::execute(
                &built,
                "main.hd",
                &program.capabilities,
                program.package_dir.as_deref(),
                &[],
                crate::node::ProviderSource::Package(Some(&program)),
                &[],
                (
                    crate::engine::Choice::named(crate::engine::EngineKind::Node),
                    level,
                    crate::engine::ProgramLimits {
                        wall_ms: Some(2000),
                    },
                    None,
                    None,
                ),
                &mut reporter,
            );
            assert_eq!(
                code,
                std::process::ExitCode::SUCCESS,
                "{profile:?} {level:?}"
            );
        }
        Ok(())
    }
}
