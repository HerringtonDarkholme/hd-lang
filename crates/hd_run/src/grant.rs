//! Capability grants as the host applies them (Capability Grants, Grant
//! Precedence, Grant Scopes, Environment Grant, and the test grant of Test
//! Environments in `spec/cli/command-line.md`): one resolved grant per
//! program, built from a table and flags, and the scope checks a provider
//! asks before it touches a resource.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};

use hd_base::path::canonicalize;
use hd_host_abi::schema::Interface;

/// One trait's value in a table or a flag (`cli.cap.value.*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantValue {
    /// `true`: no limit.
    All,
    /// `false`: a total deny.
    Deny,
    /// A list of scope entries.
    Scopes(Vec<String>),
}

/// A trait's resolved limit; a trait with none has no limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Totally denied (`cli.cap.total.*`).
    Deny,
    /// Only what these entries cover (`cli.cap.partial.*`); path entries
    /// are absolute and resolved (`cli.cap.scope.path.resolved`).
    Entries(Vec<String>),
}

/// A program's grant: the limit of each trait that has one
/// (`cli.cap.order.default`: every other trait has no limit).
///
/// Cost: the limits are indexed by key once per run, when the grant is
/// resolved; every host operation's check is one O(log L) probe for L
/// limited traits, not a scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    limits: BTreeMap<String, Limit>,
    /// The root manifest's consent to load package host providers, and
    /// every total deny: the one check of [`Consent`].
    pub consent: Consent,
}

/// What the root manifest and the flags say about loading a provider
/// (`cli.host.package.manifest-consent`, `no-flag-consent`,
/// `cli.cap.order.deny`), indexed once by key: `false` for a key that the
/// table or any flag denies, `true` for one whose table value is an
/// explicit `true` and that nothing denies. A flag's `true` consents to
/// nothing. Every host asks this one index: `hd`'s `denied-capability`
/// preflight, the Node provider selection and Wasmtime's native preflight,
/// so the same manifest gets the same answer on each.
///
/// Cost: building it is O((t + f) log k) for t table entries, f flags and
/// k distinct keys; a probe is O(log k).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Consent(BTreeMap<String, bool>);

/// Why the root manifest does not let a package host trait's provider load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageRefusal<'a> {
    /// The table or a flag sets this source path `false`.
    Denied(&'a str),
    /// No source path of the trait has an explicit `true` in the table;
    /// the first path, which the fix names, if it has any.
    Absent(Option<&'a str>),
}

impl Consent {
    /// The index of a table and the flags (`Grant Precedence`).
    #[must_use]
    pub fn new(table: &[(String, GrantValue)], flags: &[(String, GrantValue)]) -> Consent {
        let mut keys = BTreeMap::new();
        for (key, value) in table {
            let consents = match value {
                GrantValue::Deny => false,
                GrantValue::All => true,
                GrantValue::Scopes(_) => continue,
            };
            // A deny always wins (`cli.cap.order.deny`).
            *keys.entry(key.clone()).or_insert(consents) &= consents;
        }
        for (key, value) in flags {
            if *value == GrantValue::Deny {
                keys.insert(key.clone(), false);
            }
        }
        Consent(keys)
    }

    /// Each key the index decides and whether it consents, in key order.
    /// [`Consent::new`] with these as table values (`true` as
    /// [`GrantValue::All`], `false` as [`GrantValue::Deny`]) rebuilds it,
    /// which is how a durable run pins it.
    pub fn entries(&self) -> impl Iterator<Item = (&str, bool)> {
        self.0
            .iter()
            .map(|(key, consents)| (key.as_str(), *consents))
    }

    /// Whether the table or a flag totally denies `key`.
    #[must_use]
    pub fn denies(&self, key: &str) -> bool {
        self.0.get(key) == Some(&false)
    }

    /// The source path through which the root manifest consents to load a
    /// provider for `interface`: none of its paths denied, and one with an
    /// explicit table `true`. O(s log k) for its s source paths.
    pub fn package<'a>(&self, interface: &'a Interface) -> Result<&'a str, PackageRefusal<'a>> {
        self.package_selectors(&interface.selectors)
    }

    /// The same consent check for metadata-only dependency fetching.
    pub fn package_selectors<'a>(
        &self,
        selectors: &'a [String],
    ) -> Result<&'a str, PackageRefusal<'a>> {
        let mut consented = None;
        for path in selectors {
            match self.0.get(path.as_str()) {
                Some(false) => return Err(PackageRefusal::Denied(path)),
                Some(true) if consented.is_none() => consented = Some(path.as_str()),
                _ => {}
            }
        }
        consented.ok_or(PackageRefusal::Absent(
            selectors.first().map(String::as_str),
        ))
    }
}

impl PackageRefusal<'_> {
    /// The refusal of `interface`'s provider, naming its nominal identity.
    #[must_use]
    pub fn message(&self, interface: &Interface) -> String {
        let name = &interface.identity;
        match self {
            PackageRefusal::Denied(path) => {
                format!("package capability denied: {name}, by a `false` grant of `{path}`")
            }
            PackageRefusal::Absent(Some(path)) => format!(
                "package capability {name} is not granted; add `\"{path}\" = true` to the app's `[capabilities]` table"
            ),
            PackageRefusal::Absent(None) => format!(
                "package capability {name} has no source path the app's `[capabilities]` table can grant"
            ),
        }
    }
}

/// The traits whose scope entries are paths.
const PATH_KEYS: &[&str] = &["FsRead", "FsWrite"];

/// A path with `..` and `.` resolved by its text alone: `a/b/../c` is
/// `a/c`, whatever `a/b` is.
#[must_use]
pub fn lexical_path(path: &Path) -> PathBuf {
    let mut lexical = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                lexical.pop();
            }
            Component::CurDir => {}
            other => lexical.push(other),
        }
    }
    lexical
}

/// A path resolved as the OS resolves it, so no path escapes a granted
/// directory (`cli.cap.scope.path.resolved`): the longest existing prefix
/// by the OS, then each further name, following a symbolic link there
/// (even one whose target does not exist) before the `..` after it, as a
/// write or `create_dir_all` would. A name that does not exist is kept as
/// it is, and a `..` after it removes it. Windows resolves every `..` by
/// its text before it follows any link, so there the path is made lexical
/// first.
#[must_use]
pub fn resolve_path(path: &Path) -> PathBuf {
    resolve_following(path, 0)
}

/// The path a filesystem refusal names and suggests granting. Preserve
/// the written spelling unless resolution changes the target; show a
/// changed target relative to the real working directory when inside it.
/// `follow` is false when the refused operation acts on the final link
/// itself rather than on its destination.
#[must_use]
pub fn refused_path(path: &Path, cwd: &Path, follow: bool) -> String {
    let base = resolve_path(cwd);
    let target = if !follow && let Some(name) = path.file_name() {
        let parent = path.parent().unwrap_or(Path::new(""));
        resolve_path(&cwd.join(parent)).join(name)
    } else {
        resolve_path(&cwd.join(path))
    };
    if target == lexical_path(&base.join(path)) {
        return path.to_string_lossy().into_owned();
    }
    let shown = target.strip_prefix(&base).unwrap_or(&target);
    if shown.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        shown
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
    }
}

/// How many symbolic links one resolution follows before it stops, as
/// the OS does with `ELOOP`; the access then fails on its own.
const MAX_LINKS: u32 = 40;

fn resolve_following(path: &Path, links: u32) -> PathBuf {
    let lexical;
    let path = if cfg!(windows) {
        lexical = lexical_path(path);
        &lexical
    } else {
        path
    };
    let parts: Vec<Component> = path.components().collect();
    let prefix = |k: usize| -> PathBuf { parts[..k].iter().collect() };
    // The longest prefix the OS resolves. A prefix resolves only when every
    // shorter one does, since the OS walks each name's directory before
    // the name, so after the whole path fails a binary search finds it.
    // Invariant: prefix `end` does not resolve; prefix `start` resolves
    // to `found`, or `start` is 0 and is checked last.
    // cost: O(log n) canonicalize calls, each O(n), for n components.
    let (mut out, start) = if let Ok(real) = real(path) {
        (real, parts.len())
    } else {
        let (mut start, mut end, mut found) = (0, parts.len(), None);
        while end - start > 1 {
            let mid = start + (end - start) / 2;
            match real(&prefix(mid)) {
                Ok(real) => (start, found) = (mid, Some(real)),
                Err(_) => end = mid,
            }
        }
        match found {
            Some(real) => (real, start),
            None => real(&prefix(0)).map_or_default(|real| (real, 0)),
        }
    };
    // How many names at the end of `out` do not exist.
    let mut missing = 0usize;
    for c in &parts[start..] {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
                missing = missing.saturating_sub(1);
            }
            Component::Normal(name) => {
                let next = out.join(name);
                if let Some(resolved) = (missing == 0).then(|| step(&next, links)).flatten() {
                    out = resolved;
                } else {
                    missing += 1;
                    out = next;
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// `path` resolved by the OS; the tests count the calls.
fn real(path: &Path) -> std::io::Result<PathBuf> {
    #[cfg(test)]
    REAL_CALLS.with(|calls| calls.set(calls.get() + 1));
    canonicalize(path)
}

#[cfg(test)]
thread_local! {
    static REAL_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `path`, whose parent is resolved, resolved by the OS, or through the
/// symbolic link it names when the link's target does not exist; `None`
/// when no such file or link exists.
fn step(path: &Path, links: u32) -> Option<PathBuf> {
    if let Ok(real) = real(path) {
        return Some(real);
    }
    let target = std::fs::read_link(path)
        .ok()
        .filter(|_| links < MAX_LINKS)?;
    let from = path.parent().unwrap_or(Path::new(""));
    Some(resolve_following(&from.join(target), links + 1))
}

impl Grants {
    /// Grant Precedence (`cli.cap.order.*`): a `false` in the table or any
    /// flag denies totally; else flags that name the trait give no limit
    /// when one says `true`, and else every entry they list; else the
    /// table's value; else no limit. Path entries of the table are
    /// relative to `table_base`, the package directory, and those of a
    /// flag to `flag_base`, the working directory
    /// (`cli.cap.scope.path.relative`).
    #[must_use]
    pub fn resolve(
        table: &[(String, GrantValue)],
        table_base: &Path,
        flags: &[(String, GrantValue)],
        flag_base: &Path,
    ) -> Grants {
        // Each key's table values and flag values, in written order, grouped
        // in one pass: O((t + f) log k) rather than a scan of both lists
        // per key.
        let mut keys: BTreeMap<&str, (Vec<&GrantValue>, Vec<&GrantValue>)> = BTreeMap::new();
        for (k, v) in table {
            keys.entry(k.as_str()).or_default().0.push(v);
        }
        for (k, v) in flags {
            keys.entry(k.as_str()).or_default().1.push(v);
        }
        let entries = |key: &str, list: &[String], base: &Path| -> Vec<String> {
            list.iter()
                .map(|e| {
                    if PATH_KEYS.contains(&key) {
                        let path = if e == "temp" {
                            std::env::temp_dir()
                        } else {
                            base.join(e)
                        };
                        resolve_path(&path).to_string_lossy().into_owned()
                    } else {
                        e.clone()
                    }
                })
                .collect()
        };
        let mut limits = BTreeMap::new();
        for (key, (in_table, in_flags)) in keys {
            let limit = if in_table
                .iter()
                .chain(&in_flags)
                .any(|v| **v == GrantValue::Deny)
            {
                Some(Limit::Deny)
            } else if !in_flags.is_empty() {
                if in_flags.iter().any(|v| **v == GrantValue::All) {
                    None
                } else {
                    let mut all = Vec::new();
                    for v in &in_flags {
                        if let GrantValue::Scopes(list) = v {
                            all.extend(entries(key, list, flag_base));
                        }
                    }
                    Some(Limit::Entries(all))
                }
            } else {
                match in_table.last() {
                    Some(GrantValue::Scopes(list)) => {
                        Some(Limit::Entries(entries(key, list, table_base)))
                    }
                    _ => None,
                }
            };
            if let Some(l) = limit {
                limits.insert(key.to_owned(), l);
            }
        }
        Grants {
            limits,
            consent: Consent::new(table, flags),
        }
    }

    /// The test grant (`cli.test.env.grant.*`): the combined production/development tables and
    /// the flags of `hd test`, by Grant Precedence, where `FsRead` also
    /// covers the package directory and the test case's temporary
    /// directory, and `FsWrite` that temporary directory, unless the
    /// trait is denied or has no limit.
    #[must_use]
    pub fn for_test(
        table: &[(String, GrantValue)],
        package_dir: &Path,
        flags: &[(String, GrantValue)],
        cwd: &Path,
        temp_dir: &Path,
    ) -> Grants {
        let mut g = Grants::resolve(table, package_dir, flags, cwd);
        let named = |key: &str| table.iter().chain(flags).any(|(k, _)| k == key);
        for (key, dirs) in [
            ("FsRead", vec![package_dir, temp_dir]),
            ("FsWrite", vec![temp_dir]),
        ] {
            let resolved: Vec<String> = dirs
                .iter()
                .map(|d| resolve_path(d).to_string_lossy().into_owned())
                .collect();
            match g.limits.get_mut(key) {
                Some(Limit::Entries(list)) => list.extend(resolved),
                Some(Limit::Deny) => {}
                None if !named(key) => {
                    g.limits.insert(key.to_owned(), Limit::Entries(resolved));
                }
                None => {}
            }
        }
        g
    }

    /// A grant of these limits, with no package consent; a key given
    /// twice keeps its last limit. Hosts resolve their grant with
    /// [`Grants::resolve`]; this builds one directly.
    #[must_use]
    pub fn with_limits(limits: impl IntoIterator<Item = (String, Limit)>) -> Grants {
        Grants {
            limits: limits.into_iter().collect(),
            consent: Consent::default(),
        }
    }

    /// A grant with no limit and this package consent.
    #[must_use]
    pub fn with_consent(consent: Consent) -> Grants {
        Grants {
            limits: BTreeMap::new(),
            consent,
        }
    }

    /// Each limited trait and its limit, in key order.
    pub fn limits(&self) -> impl Iterator<Item = (&str, &Limit)> {
        self.limits.iter().map(|(k, l)| (k.as_str(), l))
    }

    /// The limit of a trait, or `None` for no limit: one O(log L) probe.
    #[must_use]
    pub fn limit(&self, key: &str) -> Option<&Limit> {
        self.limits.get(key)
    }

    /// Whether a trait is not totally denied.
    #[must_use]
    pub fn allows(&self, key: &str) -> bool {
        self.limit(key) != Some(&Limit::Deny)
    }

    /// Whether an `FsRead` or `FsWrite` grant covers `path`, relative to
    /// `cwd` when relative: an entry covers the file it names or every
    /// path under the directory it names (`cli.cap.scope.path`). An
    /// `FsWrite` entry grants no read (`cli.cap.scope.write-not-read`),
    /// since each trait has its own limit.
    #[must_use]
    pub fn covers_path(&self, key: &str, path: &Path, cwd: &Path) -> bool {
        match self.limit(key) {
            None => true,
            Some(Limit::Deny) => false,
            Some(Limit::Entries(list)) => {
                let target = resolve_path(&cwd.join(path));
                list.iter().any(|e| target.starts_with(Path::new(e)))
            }
        }
    }

    /// Whether an `Http` or `Net` grant covers `host` and `port`
    /// (`cli.cap.scope.host`, `.host.forms`, `cli.cap.scope.net`): an
    /// entry's host matches the name, `*.example.com` every name ending in
    /// `.example.com`, and an entry's port, when it gives one, must equal
    /// `port`. An entry whose port is no port number covers nothing
    /// (`cli.cap.scope.host.port`).
    #[must_use]
    pub fn covers_host(&self, key: &str, host: &str, port: Option<u16>) -> bool {
        match self.limit(key) {
            None => true,
            Some(Limit::Deny) => false,
            Some(Limit::Entries(list)) => list.iter().any(|e| {
                let (entry_host, entry_port) = split_host(e);
                host_matches(entry_host, host) && entry_port.covers(port)
            }),
        }
    }

    /// Whether a `Net` grant covers a DNS lookup of `host`
    /// (`cli.cap.scope.net.lookup`): an entry's host matches it, whatever
    /// port the entry gives, unless that port is malformed
    /// (`cli.cap.scope.host.port`).
    #[must_use]
    pub fn covers_host_name(&self, key: &str, host: &str) -> bool {
        match self.limit(key) {
            None => true,
            Some(Limit::Deny) => false,
            Some(Limit::Entries(list)) => list.iter().any(|e| {
                let (entry_host, entry_port) = split_host(e);
                host_matches(entry_host, host) && !matches!(entry_port, EntryPort::Invalid(_))
            }),
        }
    }

    /// Whether an `Env`, `Process` or `Sys` grant covers `name`
    /// (`cli.cap.scope.env`, `.process`, `.sys`): an entry names it, or
    /// for `Env` an entry ending in `*` covers each name starting with the
    /// text before it.
    #[must_use]
    pub fn covers_name(&self, key: &str, name: &str) -> bool {
        match self.limit(key) {
            None => true,
            Some(Limit::Deny) => false,
            Some(Limit::Entries(list)) => {
                // Match Environment's Windows key rule for get, names and vars.
                // Cost: O(name bytes + visited grant bytes), no environment scan.
                let folded = (cfg!(windows) && key == "Env").then(|| name.to_uppercase());
                let name = folded.as_deref().unwrap_or(name);
                list.iter().any(|entry| {
                    let folded = (cfg!(windows) && key == "Env").then(|| entry.to_uppercase());
                    let entry = folded.as_deref().unwrap_or(entry);
                    match entry.strip_suffix('*') {
                        Some(prefix) if key == "Env" => name.starts_with(prefix),
                        _ => entry == name,
                    }
                })
            }
        }
    }
}

/// Why a server provider has no address to listen on
/// (`cli.cap.scope.server.*`); each is the `ServerError` of the same name
/// that `start!` returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenRefusal {
    /// `ServerError.Listen(address, message)`: `HD_SERVER_PORT` is no port
    /// number, or the address is no IP address.
    Listen {
        address: String,
        message: &'static str,
    },
    /// `ServerError.NotGranted(address)`: no `HttpServer` entry covers it.
    NotGranted(String),
}

/// The host a server listens on under an `HttpServer` grant with no limit
/// (`cli.cap.scope.server.default`).
pub const SERVER_HOST: &str = "127.0.0.1";
/// The port a server listens on when neither `HD_SERVER_PORT` nor the
/// chosen `HttpServer` entry names one (`cli.cap.scope.server.default`).
pub const SERVER_PORT: u16 = 8080;

impl Grants {
    /// The address a server provider listens on, from the `HttpServer`
    /// grant and `port`, the text of `HD_SERVER_PORT` when it is set
    /// (`cli.cap.scope.server.*`). With no limit it is `127.0.0.1` at
    /// `port` or 8080. Under a list, `port` picks the first entry that
    /// covers it; with no `port` the first entry is the address, at its
    /// port or 8080. Every host asks this one function, or its Node twin
    /// `listenAddress` in `host/core.ts`, so both pick the same address.
    ///
    /// Cost: one pass over the entries, no allocation unless refused.
    ///
    /// # Errors
    ///
    /// `Listen` when `port` is no port number or the chosen host is no IP
    /// address; `NotGranted` when no entry covers the port.
    pub fn listen_address(&self, port: Option<&str>) -> Result<SocketAddr, ListenRefusal> {
        let entries: Option<&[String]> = match self.limit("HttpServer") {
            None => None,
            // A total deny never reaches a provider call; it covers nothing.
            Some(Limit::Deny) => Some(&[]),
            Some(Limit::Entries(list)) => Some(list),
        };
        let first = entries.and_then(<[String]>::first).map(|e| split_host(e));
        let fallback = first.map_or(SERVER_HOST, |(host, _)| host);
        let wanted = match port {
            None => None,
            Some(text) => Some(port_number(text).ok_or_else(|| ListenRefusal::Listen {
                address: join_address(fallback, text),
                message: "HD_SERVER_PORT is no port number",
            })?),
        };
        if let (None, Some((host, EntryPort::Invalid(text)))) = (wanted, first) {
            return Err(ListenRefusal::Listen {
                address: join_address(host, text),
                message: "the HttpServer entry's port is no port number",
            });
        }
        let (host, port) = match entries {
            None => (SERVER_HOST, wanted.unwrap_or(SERVER_PORT)),
            Some(list) => {
                let chosen = match wanted {
                    Some(port) => list
                        .iter()
                        .map(|e| split_host(e))
                        .find(|(_, at)| at.covers(Some(port)))
                        .map(|(host, _)| (host, port)),
                    None => first.map(|(host, at)| match at {
                        EntryPort::At(at) => (host, at),
                        EntryPort::Any | EntryPort::Invalid(_) => (host, SERVER_PORT),
                    }),
                };
                chosen.ok_or_else(|| {
                    ListenRefusal::NotGranted(join_address(fallback, wanted.unwrap_or(SERVER_PORT)))
                })?
            }
        };
        match host.parse::<IpAddr>() {
            Ok(ip) => Ok(SocketAddr::new(ip, port)),
            Err(_) => Err(ListenRefusal::Listen {
                address: join_address(host, port),
                message: "a server listens only on an IP address",
            }),
        }
    }
}

/// A decimal port number from 0 to 65535, digits only.
fn port_number(text: &str) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `host:port`, with an IPv6 host in brackets, as `SocketAddr` prints it.
fn join_address(host: &str, port: impl std::fmt::Display) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Whether an entry's host matches `host` (`cli.cap.scope.host.forms`,
/// `.host.case`): equal ignoring ASCII case, or for `*.example.com` a name
/// ending in it.
fn host_matches(entry: &str, host: &str) -> bool {
    match entry.strip_prefix("*.") {
        Some(suffix) => host.len().checked_sub(suffix.len()).is_some_and(|at| {
            let (head, tail) = host.as_bytes().split_at(at);
            tail.eq_ignore_ascii_case(suffix.as_bytes()) && head.ends_with(b".") && head.len() > 1
        }),
        None => entry.eq_ignore_ascii_case(host),
    }
}

/// The port of an `Http`, `Net` or `HttpServer` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryPort<'a> {
    /// The entry gives no port, so it covers every port.
    Any,
    At(u16),
    /// The text after the host's colon is no port number, as `99999`,
    /// `+80` or nothing. The entry covers nothing
    /// (`cli.cap.scope.host.port`), so a typo never widens a grant.
    Invalid(&'a str),
}

impl EntryPort<'_> {
    /// Whether an entry with this port covers a connection at `port`,
    /// `None` when the connection's port is unknown.
    fn covers(self, port: Option<u16>) -> bool {
        match self {
            Self::Any => true,
            Self::At(at) => Some(at) == port,
            Self::Invalid(_) => false,
        }
    }
}

/// An entry's host and port: `host`, `host:port`, `[v6]` or `[v6]:port`.
/// A port is read by `port_number`, the rule `HD_SERVER_PORT` follows too.
fn split_host<'a>(entry: &'a str) -> (&'a str, EntryPort<'a>) {
    let port = |text: &'a str| port_number(text).map_or(EntryPort::Invalid(text), EntryPort::At);
    if let Some(rest) = entry.strip_prefix('[') {
        return match rest.split_once(']') {
            None | Some((_, "")) => (rest.strip_suffix(']').unwrap_or(rest), EntryPort::Any),
            Some((host, after)) => (
                host,
                after
                    .strip_prefix(':')
                    .map_or(EntryPort::Invalid(after), port),
            ),
        };
    }
    match entry.rsplit_once(':') {
        Some((host, text)) if !host.contains(':') => (host, port(text)),
        _ => (entry, EntryPort::Any),
    }
}

/// The notice of a set variable that an `Env` grant does not cover
/// (`cli.cap.env.notice.text`); the host writes it once per name in a run
/// (`cli.cap.env.notice`).
#[must_use]
pub fn env_notice(name: &str) -> String {
    format!("hd: env {name} is set but not granted; run with --cap Env={name}")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use hd_host_abi::schema::{Identity, Interface};

    use super::{Consent, GrantValue, Grants, Limit, ListenRefusal, PackageRefusal, env_notice};
    use crate::resolve_path;

    fn kv(key: &str, v: GrantValue) -> (String, GrantValue) {
        (key.to_owned(), v)
    }

    fn scopes(list: &[&str]) -> GrantValue {
        GrantValue::Scopes(list.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn temp_scope_resolves_for_both_filesystem_traits_and_flag_bases() {
        let base = std::env::current_dir().expect("working directory");
        let value = GrantValue::Scopes(vec!["temp".into()]);
        let grants = Grants::resolve(
            &[("FsRead".into(), value.clone())],
            &base,
            &[("FsWrite".into(), value)],
            &base.join("other"),
        );
        let root = resolve_path(&std::env::temp_dir());
        for key in ["FsRead", "FsWrite"] {
            assert_eq!(
                grants.limit(key),
                Some(&Limit::Entries(vec![root.to_string_lossy().into_owned()]))
            );
            assert!(grants.covers_path(key, &root.join("child"), &base));
        }
        let literal = Grants::resolve(
            &[("FsWrite".into(), GrantValue::Scopes(vec!["./temp".into()]))],
            &base,
            &[],
            &base,
        );
        assert_eq!(
            literal.limit("FsWrite"),
            Some(&Limit::Entries(vec![
                resolve_path(&base.join("temp"))
                    .to_string_lossy()
                    .into_owned()
            ]))
        );
        let program = Grants::resolve(
            &[("Process".into(), GrantValue::Scopes(vec!["temp".into()]))],
            &base,
            &[],
            &base,
        );
        assert_eq!(
            program.limit("Process"),
            Some(&Limit::Entries(vec!["temp".into()]))
        );
    }

    #[test]
    fn precedence_deny_then_flags_then_table_then_no_limit() {
        let base = std::env::temp_dir();
        let table = [
            kv("FsRead", scopes(&["data/"])),
            kv("Process", GrantValue::Deny),
            kv("Http", scopes(&["api.example.com"])),
        ];
        let flags = [
            kv("FsRead", scopes(&["out/"])),
            kv("Process", GrantValue::All),
            kv("Env", GrantValue::All),
        ];
        let g = Grants::resolve(&table, &base, &flags, &base);
        assert_eq!(g.limit("Process"), Some(&Limit::Deny));
        assert!(!g.allows("Process"));
        assert!(g.covers_path("FsRead", Path::new("out/a.txt"), &base));
        assert!(!g.covers_path("FsRead", Path::new("data/a.txt"), &base));
        assert!(!g.covers_path("FsRead", Path::new("out/../data/a.txt"), &base));
        assert!(g.covers_host("Http", "api.example.com", Some(443)));
        assert!(g.covers_name("Env", "HOME"));
        assert!(g.covers_name("Console", "anything"));
        assert_eq!(g.limit("Console"), None);
    }

    #[test]
    fn resolve_groups_each_keys_values_in_written_order() {
        // A combined production and development table may name a key twice:
        // the last table value is the limit, and the keys come out sorted
        // however they were written.
        let base = std::env::temp_dir();
        let table = [
            kv("Net", scopes(&["a.example"])),
            kv("Http", scopes(&["first.example"])),
            kv("Http", scopes(&["last.example"])),
        ];
        let flags = [kv("Env", scopes(&["HOME"])), kv("Env", scopes(&["PATH"]))];
        let g = Grants::resolve(&table, &base, &flags, &base);
        let keys: Vec<&str> = g.limits().map(|(k, _)| k).collect();
        assert_eq!(keys, ["Env", "Http", "Net"]);
        assert_eq!(
            g.limit("Http"),
            Some(&Limit::Entries(vec!["last.example".into()]))
        );
        assert_eq!(
            g.limit("Env"),
            Some(&Limit::Entries(vec!["HOME".into(), "PATH".into()]))
        );
    }

    fn root(selectors: &[&str]) -> Interface {
        Interface {
            identity: Identity {
                package: "example.org/sdk".into(),
                version: "1.2.3".into(),
                trait_path: "server.Server".into(),
            },
            module: "hd:pkg:server".into(),
            selectors: selectors.iter().map(|s| (*s).to_owned()).collect(),
            handle: false,
            methods: vec![],
        }
    }

    #[test]
    fn package_consent_needs_an_explicit_table_true_and_no_deny() {
        let (a, b) = ("dep.sdk.server.Server", "pkg.server.Server");
        let consent = |table: &[(String, GrantValue)], flags: &[(String, GrantValue)]| {
            Consent::new(table, flags)
        };
        let one = root(&[a]);
        // The table's `true` consents; `resolve` builds the same index.
        let table = [kv(a, GrantValue::All)];
        assert_eq!(consent(&table, &[]).package(&one), Ok(a));
        let base = std::env::temp_dir();
        assert_eq!(
            Grants::resolve(&table, &base, &[], &base).consent,
            consent(&table, &[])
        );
        // Nothing, a flag's `true` (`no-flag-consent`) and a scope list
        // consent to nothing; the refusal names the first path.
        for (table, flags) in [
            (vec![], vec![]),
            (vec![], vec![kv(a, GrantValue::All)]),
            (vec![kv(a, scopes(&["x"]))], vec![]),
        ] {
            assert_eq!(
                consent(&table, &flags).package(&one),
                Err(PackageRefusal::Absent(Some(a)))
            );
        }
        // A deny wins over a `true` wherever either is written.
        for (table, flags) in [
            (vec![kv(a, GrantValue::Deny)], vec![]),
            (
                vec![kv(a, GrantValue::All), kv(a, GrantValue::Deny)],
                vec![],
            ),
            (
                vec![kv(a, GrantValue::Deny), kv(a, GrantValue::All)],
                vec![],
            ),
            (vec![kv(a, GrantValue::All)], vec![kv(a, GrantValue::Deny)]),
        ] {
            let index = consent(&table, &flags);
            assert!(index.denies(a));
            assert_eq!(index.package(&one), Err(PackageRefusal::Denied(a)));
        }
        // Two source paths of one trait: either consents, any deny refuses,
        // whichever comes first.
        let two = root(&[a, b]);
        assert_eq!(consent(&[kv(b, GrantValue::All)], &[]).package(&two), Ok(b));
        for flags in [vec![kv(a, GrantValue::Deny)], vec![kv(b, GrantValue::Deny)]] {
            let index = consent(&[kv(a, GrantValue::All), kv(b, GrantValue::All)], &flags);
            assert!(matches!(
                index.package(&two),
                Err(PackageRefusal::Denied(_))
            ));
        }
        // A trait with no source path has nothing to consent through.
        assert_eq!(
            consent(&table, &[]).package(&root(&[])),
            Err(PackageRefusal::Absent(None))
        );
        assert!(!consent(&table, &[]).denies("Console"));
    }

    /// Contract shared with `resolvePath` in `host/node-files.ts`: the nearest
    /// existing ancestor is resolved by the OS and the rest appended, so
    /// a grant entry and an accessed path that do not exist yet agree.
    #[test]
    fn resolve_path_resolves_the_existing_ancestor_and_appends_the_rest() {
        let dir = std::env::temp_dir();
        let real = hd_base::path::canonicalize(&dir).expect("temp dir");
        assert_eq!(super::resolve_path(&dir), real);
        assert_eq!(
            super::resolve_path(&dir.join("hd-no-such").join("x").join("..").join("y.txt")),
            real.join("hd-no-such").join("y.txt")
        );
        // `..` cannot leave a granted directory through the new tail.
        let g = Grants::resolve(&[kv("FsWrite", scopes(&["out/"]))], &dir, &[], &dir);
        assert!(g.covers_path("FsWrite", Path::new("out/new/a.txt"), &dir));
        assert!(!g.covers_path("FsWrite", Path::new("out/../top.txt"), &dir));
        assert!(!g.covers_path("FsWrite", Path::new("out-other/a.txt"), &dir));
    }

    /// A path whose last components do not exist finds its longest
    /// existing prefix in O(log n) OS calls, not one per missing component
    /// (as `resolvePath` in `host/node-files.ts`): 6 calls at 9 missing
    /// names and 9 at 81, where one call per name took 11 and 83.
    #[test]
    fn resolve_path_of_a_missing_tail_asks_the_os_a_logarithmic_number_of_times() {
        let dir = hd_base::path::canonicalize(std::env::temp_dir()).expect("temp dir");
        let counts: Vec<usize> = [8, 80]
            .iter()
            .map(|&missing| {
                let path =
                    (0..missing).fold(dir.join("hd-no-such"), |p, i| p.join(format!("m{i}")));
                super::REAL_CALLS.with(|calls| calls.set(0));
                assert_eq!(super::resolve_path(&path), path);
                super::REAL_CALLS.with(std::cell::Cell::get)
            })
            .collect();
        assert!(
            counts[1] - counts[0] <= 4,
            "OS calls at 9 and 81 missing names: {counts:?}"
        );
    }

    #[test]
    fn plain_refusals_keep_the_written_path() {
        let cwd = std::env::temp_dir();
        for path in ["plain.txt", "new/../plain.txt", "new/./plain.txt"] {
            for follow in [true, false] {
                assert_eq!(super::refused_path(Path::new(path), &cwd, follow), path);
            }
        }
        let absolute = super::resolve_path(&cwd).join("plain.txt");
        assert_eq!(
            super::refused_path(&absolute, &cwd, true),
            absolute.to_string_lossy()
        );
    }

    /// A `..` after a symbolic link goes up from where the link leads, as
    /// the OS resolves it, and a link whose target does not exist yet is
    /// followed too, as a write through it would be (#399).
    #[cfg(unix)]
    #[test]
    fn resolve_path_follows_each_link_before_the_dot_dot_after_it() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("hd-grant-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("granted/sub/deep")).unwrap();
        std::fs::create_dir_all(dir.join("outside/deep")).unwrap();
        let real = hd_base::path::canonicalize(&dir).unwrap();
        symlink("../outside/deep", dir.join("granted/link")).unwrap();
        symlink("sub/deep", dir.join("granted/inlink")).unwrap();
        symlink("../outside/made", dir.join("granted/broken")).unwrap();
        for (path, resolved) in [
            ("granted/link/../x", "outside/x"),
            ("granted/link/new/../../y", "outside/y"),
            ("granted/inlink/../y", "granted/sub/y"),
            ("granted/sub/../y", "granted/y"),
            ("granted/broken", "outside/made"),
            ("granted/broken/z", "outside/made/z"),
            ("granted/missing/../link/made", "outside/deep/made"),
            ("granted/missing/a/../../y", "granted/y"),
        ] {
            assert_eq!(
                super::resolve_path(&dir.join(path)),
                real.join(resolved),
                "{path}"
            );
        }
        let g = Grants::resolve(&[kv("FsRead", scopes(&["granted"]))], &dir, &[], &dir);
        assert!(!g.covers_path("FsRead", Path::new("granted/link/../x"), &dir));
        assert!(g.covers_path("FsRead", Path::new("granted/inlink/../y"), &dir));
        for (written, shown) in [
            ("granted/link/../x", "outside/x"),
            ("granted/link/x", "outside/deep/x"),
            ("granted/broken/z", "outside/made/z"),
            ("granted/sub/../y", "granted/sub/../y"),
        ] {
            assert_eq!(super::refused_path(Path::new(written), &dir, true), shown);
        }
        assert_eq!(
            super::refused_path(Path::new("link/../x"), &dir.join("granted"), true),
            real.join("outside/x").to_string_lossy()
        );
        assert_eq!(
            super::refused_path(Path::new("granted/link"), &dir, false),
            "granted/link"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hosts_names_and_the_env_notice() {
        let here = Path::new("/");
        let g = Grants::resolve(
            &[
                kv(
                    "Http",
                    scopes(&["*.example.com", "localhost:8080", "[::1]:9"]),
                ),
                kv("Env", scopes(&["HOME", "APP_*"])),
                kv("Sys", scopes(&["os"])),
            ],
            here,
            &[],
            here,
        );
        assert!(g.covers_host("Http", "api.example.com", None));
        assert!(!g.covers_host("Http", "example.com", None));
        assert!(g.covers_host("Http", "localhost", Some(8080)));
        assert!(!g.covers_host("Http", "localhost", Some(80)));
        assert!(g.covers_host("Http", "::1", Some(9)));
        assert!(g.covers_name("Env", "APP_MODE") && !g.covers_name("Env", "PATH"));
        assert!(g.covers_name("Sys", "os") && !g.covers_name("Sys", "arch"));
        assert_eq!(
            env_notice("PATH"),
            "hd: env PATH is set but not granted; run with --cap Env=PATH"
        );
    }

    /// `cli.cap.scope.host.port`: an entry whose port is no port number
    /// covers no address at all, never every port of its host.
    #[test]
    fn an_entry_with_a_malformed_port_covers_nothing() {
        for entry in [
            "db:99999",
            "db:+80",
            "db:",
            "db:80x",
            "[::1]:99999",
            "[::1]x",
        ] {
            let host = if entry.starts_with('[') { "::1" } else { "db" };
            let g = Grants::with_limits(vec![(
                "Net".to_owned(),
                Limit::Entries(vec![entry.to_owned()]),
            )]);
            for port in [None, Some(80), Some(99), Some(34463)] {
                assert!(!g.covers_host("Net", host, port), "{entry} covers {port:?}");
            }
            assert!(!g.covers_host_name("Net", host), "{entry} covers a lookup");
        }
        let g = Grants::with_limits(vec![(
            "Net".to_owned(),
            Limit::Entries(vec!["db:+80".to_owned(), "db:0080".to_owned()]),
        )]);
        assert!(g.covers_host("Net", "db", Some(80)) && !g.covers_host("Net", "db", Some(81)));
        assert!(g.covers_host_name("Net", "db") && !g.covers_host_name("Net", "db2"));
    }

    /// `cli.cap.scope.host.case`: only ASCII letters match without case, so
    /// the Kelvin sign (U+212A) in an entry never matches `k`.
    #[test]
    fn a_host_matches_ignoring_ascii_case_only() {
        let g = Grants::with_limits(vec![(
            "Net".to_owned(),
            Limit::Entries(vec![
                "\u{212A}iwi.example".to_owned(),
                "Fig.Example".to_owned(),
            ]),
        )]);
        assert!(!g.covers_host("Net", "kiwi.example", Some(80)));
        assert!(!g.covers_host_name("Net", "kiwi.example"));
        assert!(g.covers_host("Net", "\u{212A}iwi.example", Some(80)));
        assert!(
            g.covers_host("Net", "fig.example", Some(80))
                && g.covers_host_name("Net", "FIG.EXAMPLE")
        );
        // A wildcard's ending compares the same way.
        let g = Grants::with_limits(vec![(
            "Net".to_owned(),
            Limit::Entries(vec!["*.Example.com".to_owned(), "*.\u{212A}iwi".to_owned()]),
        )]);
        assert!(g.covers_host("Net", "one.EXAMPLE.com", Some(80)));
        assert!(g.covers_host_name("Net", "a.b.example.COM"));
        assert!(
            !g.covers_host_name("Net", "EXAMPLE.com") && !g.covers_host_name("Net", "one.kiwi")
        );
    }

    #[test]
    fn server_listen_address_follows_the_grant_and_the_port_variable() {
        let at = |limit: Option<&[&str]>, port: Option<&str>| {
            let limits = limit.map(|list| {
                (
                    "HttpServer".to_owned(),
                    Limit::Entries(list.iter().map(|e| (*e).to_owned()).collect()),
                )
            });
            Grants::with_limits(limits)
                .listen_address(port)
                .map(|a| a.to_string())
        };
        let refused = |address: &str| Err(ListenRefusal::NotGranted(address.to_owned()));
        // No limit: loopback, at the variable's port or 8080.
        assert_eq!(at(None, None), Ok("127.0.0.1:8080".to_owned()));
        assert_eq!(at(None, Some("0")), Ok("127.0.0.1:0".to_owned()));
        // One entry is the address; the variable overrides only a port the entry covers.
        let one: &[&str] = &["0.0.0.0:9000"];
        assert_eq!(at(Some(one), None), Ok("0.0.0.0:9000".to_owned()));
        assert_eq!(at(Some(one), Some("9000")), Ok("0.0.0.0:9000".to_owned()));
        assert_eq!(at(Some(one), Some("9001")), refused("0.0.0.0:9001"));
        // An entry without a port covers every port and defaults to 8080.
        let any: &[&str] = &["[::1]"];
        assert_eq!(at(Some(any), None), Ok("[::1]:8080".to_owned()));
        assert_eq!(at(Some(any), Some("3000")), Ok("[::1]:3000".to_owned()));
        // The variable picks the first entry that covers its port.
        let two: &[&str] = &["127.0.0.1:8080", "0.0.0.0:9000", "10.0.0.1"];
        assert_eq!(at(Some(two), None), Ok("127.0.0.1:8080".to_owned()));
        assert_eq!(at(Some(two), Some("9000")), Ok("0.0.0.0:9000".to_owned()));
        assert_eq!(at(Some(two), Some("7")), Ok("10.0.0.1:7".to_owned()));
        // An empty list covers nothing.
        assert_eq!(at(Some(&[]), None), refused("127.0.0.1:8080"));
        assert_eq!(at(Some(&[]), Some("80")), refused("127.0.0.1:80"));
        // The variable is digits only; a chosen host must be an IP address.
        for text in ["", "+80", "65536", "8080 ", "http"] {
            assert_eq!(
                at(None, Some(text)),
                Err(ListenRefusal::Listen {
                    address: format!("127.0.0.1:{text}"),
                    message: "HD_SERVER_PORT is no port number",
                })
            );
        }
        // An entry with a malformed port covers no port and is no address.
        let bad: &[&str] = &["0.0.0.0:99999", "127.0.0.1"];
        assert_eq!(at(Some(bad), Some("3000")), Ok("127.0.0.1:3000".to_owned()));
        assert_eq!(
            at(Some(&["0.0.0.0:+80"]), Some("80")),
            refused("0.0.0.0:80")
        );
        assert_eq!(
            at(Some(bad), None),
            Err(ListenRefusal::Listen {
                address: "0.0.0.0:99999".to_owned(),
                message: "the HttpServer entry's port is no port number",
            })
        );
        assert_eq!(
            at(Some(&["localhost:8080"]), None),
            Err(ListenRefusal::Listen {
                address: "localhost:8080".to_owned(),
                message: "a server listens only on an IP address",
            })
        );
    }

    #[test]
    fn environment_grants_follow_host_case_rules_for_names_and_prefixes() {
        let grants = Grants::with_limits(vec![
            (
                "Env".into(),
                Limit::Entries(vec!["Path".into(), "App_*".into()]),
            ),
            ("Process".into(), Limit::Entries(vec!["Tool".into()])),
            ("Sys".into(), Limit::Entries(vec!["Os".into()])),
        ]);
        assert!(grants.covers_name("Env", "Path"));
        assert_eq!(grants.covers_name("Env", "PATH"), cfg!(windows));
        assert_eq!(grants.covers_name("Env", "path"), cfg!(windows));
        assert!(grants.covers_name("Env", "App_MODE"));
        assert_eq!(grants.covers_name("Env", "APP_MODE"), cfg!(windows));
        assert!(!grants.covers_name("Env", "APP"));
        assert!(!grants.covers_name("Env", "PATH_EXTRA"));
        assert!(!grants.covers_name("Process", "TOOL"));
        assert!(!grants.covers_name("Sys", "OS"));
    }

    #[test]
    fn the_test_grant_reads_the_package_and_writes_its_temp_dir() {
        let pkg = std::env::temp_dir().join("hd-grant-pkg");
        let tmp = std::env::temp_dir().join("hd-grant-tmp");
        let g = Grants::for_test(&[], &pkg, &[], &pkg, &tmp);
        assert!(g.covers_path("FsRead", Path::new("fixtures/a.csv"), &pkg));
        assert!(g.covers_path("FsWrite", &tmp.join("out.csv"), &pkg));
        assert!(!g.covers_path("FsWrite", Path::new("out.csv"), &pkg));
        let open = Grants::for_test(&[kv("FsWrite", GrantValue::All)], &pkg, &[], &pkg, &tmp);
        assert!(open.covers_path("FsWrite", Path::new("out.csv"), &pkg));
        // A scoped trait gains the test directories; a denied one stays
        // denied.
        let table = [
            kv("FsRead", scopes(&["data"])),
            kv("FsWrite", GrantValue::Deny),
        ];
        let scoped = Grants::for_test(&table, &pkg, &[], &pkg, &tmp);
        assert!(scoped.covers_path("FsRead", Path::new("data/a.csv"), &pkg));
        assert!(scoped.covers_path("FsRead", &tmp.join("in.csv"), &pkg));
        assert!(scoped.covers_path("FsRead", Path::new("fixtures/a.csv"), &pkg));
        assert!(!scoped.covers_path("FsWrite", &tmp.join("out.csv"), &pkg));
    }

    #[test]
    fn a_built_grant_is_keyed_once_and_keeps_a_keys_last_limit() {
        let g = Grants::with_limits([
            ("Net".into(), Limit::Deny),
            ("Env".into(), Limit::Entries(vec!["HOME".into()])),
            ("Net".into(), Limit::Entries(vec!["a.example".into()])),
        ]);
        let keys: Vec<&str> = g.limits().map(|(k, _)| k).collect();
        assert_eq!(keys, ["Env", "Net"]);
        assert!(g.allows("Net") && g.covers_host("Net", "a.example", None));
        assert_eq!(g.limit("Console"), None);
        let consent = Consent::new(&[kv("pkg.Server", GrantValue::All)], &[]);
        let consented = Grants::with_consent(consent.clone());
        assert_eq!(consented.consent, consent);
        assert_eq!(consented.limits().count(), 0);
    }
}
