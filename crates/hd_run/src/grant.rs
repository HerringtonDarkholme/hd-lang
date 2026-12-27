//! What a program may do of its host (Capability Grants, Grant Scopes and
//! Environment Grant in `spec/cli/command-line.md`): its limits, as the program
//! `hd` put them together (`selfhost/src/command/limits.hd`), and the questions
//! that a provider asks before it touches a resource. What an entry covers is
//! decided in hd (`selfhost/src/run`, by [`crate::rules`]); only that a trait
//! has no limit, or is denied, is read off here.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_host_abi::schema::Interface;

use crate::rules::answer;
use parts::Parts;

mod parts;

/// The jobs' numbers (`selfhost/src/run/jobs.hd`).
const NAMES: u8 = 1;
const HOST: u8 = 2;
const LISTEN: u8 = 3;
const PLACE: u8 = 4;
const REFUSED: u8 = 5;
const REAL: u8 = 6;
const CONSENT: u8 = 7;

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
/// Cost: one probe for a trait without a limit or a denied one. One with
/// entries costs a job in hd, about 1.5 microseconds and a pass over them,
/// which a name of the environment or of the system costs once.
#[derive(Clone, Debug, Default)]
pub struct Grants {
    limits: BTreeMap<String, Limit>,
    /// The root manifest's consent to load package host providers.
    pub consent: Consent,
    /// Whether each `Env` and `Sys` name that was asked about is covered: the
    /// variables that are set and the system's facts, so a program cannot grow
    /// it.
    covered: Arc<Mutex<BTreeMap<String, bool>>>,
}

impl PartialEq for Grants {
    fn eq(&self, other: &Grants) -> bool {
        (&self.limits, &self.consent) == (&other.limits, &other.consent)
    }
}

impl Eq for Grants {}

/// Which package host traits' providers may load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consent {
    /// Each: the program is `hd`'s own, and `hd` is what provides them.
    Own,
    /// What the root manifest and the flags say of each name
    /// (`cli.host.package.manifest-consent`): `true` for an explicit `true` of
    /// the table, `false` for a deny.
    Says(BTreeMap<String, bool>),
}

impl Default for Consent {
    fn default() -> Consent {
        Consent::Says(BTreeMap::new())
    }
}

impl FromIterator<(String, bool)> for Consent {
    fn from_iter<I: IntoIterator<Item = (String, bool)>>(entries: I) -> Consent {
        Consent::Says(entries.into_iter().collect())
    }
}

impl Consent {
    /// What each name says, in their order: what a durable run pins.
    pub fn entries(&self) -> impl Iterator<Item = (&str, bool)> {
        let says = match self {
            Consent::Own => None,
            Consent::Says(says) => Some(says),
        };
        let says = says.into_iter().flatten();
        says.map(|(name, consents)| (name.as_str(), *consents))
    }

    /// Whether the provider of `interface` may load.
    ///
    /// # Errors
    /// Why not, in the words of its refusal.
    ///
    /// cost: one job, once for each package host trait of a program.
    pub fn package(&self, interface: &Interface) -> Result<(), String> {
        let Consent::Says(says) = self else {
            return Ok(());
        };
        let mut job = job(CONSENT);
        job.len_of(&Vec::from_iter(says));
        for (name, consents) in says {
            job.str(name);
            job.u8(u8::from(*consents));
        }
        job.str(&interface.identity.to_string());
        texts(&mut job, &interface.selectors);
        let answer = answer(&job.bytes, &mut nothing);
        let r = &mut Reader::new(&answer);
        match r.u8() {
            0 => Err(r.str().to_owned()),
            _ => Ok(()),
        }
    }
}

fn job(kind: u8) -> Writer {
    let mut job = Writer::default();
    job.u8(kind);
    job
}

fn texts(job: &mut Writer, texts: &[impl AsRef<str>]) {
    job.len_of(texts);
    for text in texts {
        job.str(text.as_ref());
    }
}

/// Answers a job that asks for nothing.
fn nothing(_: &[u8]) -> Vec<u8> {
    Vec::new()
}

/// Whether Windows resolves the paths: each `..` by its text first.
const BY_TEXT: u8 = if cfg!(windows) { 1 } else { 0 };

/// `path` as the OS resolves it, so that no path escapes a granted directory
/// (`cli.cap.scope.path.resolved`): each link followed, one to nothing too, and
/// what is not there kept.
///
/// cost: one job, and what it asks of the disk.
#[must_use]
pub fn resolve_path(path: &Path) -> PathBuf {
    let mut parts = Parts::default();
    let mut job = job(REAL);
    job.u8(BY_TEXT);
    parts.put(&mut job, path);
    let answer = answer(&job.bytes, &mut |question| parts.disk(question));
    parts.read(&mut Reader::new(&answer))
}

/// The path that a filesystem refusal names and suggests to grant: as it is
/// written, unless a link leads somewhere else. `follow` is false when the
/// refused operation is on the last link itself.
///
/// cost: as [`resolve_path`] of two paths.
#[must_use]
pub fn refused_path(path: &Path, cwd: &Path, follow: bool) -> String {
    let mut parts = Parts::default();
    let mut job = job(REFUSED);
    job.u8(BY_TEXT);
    job.u8(u8::from(follow));
    parts.put(&mut job, cwd);
    parts.put(&mut job, path);
    let answer = answer(&job.bytes, &mut |question| parts.disk(question));
    let r = &mut Reader::new(&answer);
    if r.u8() == 0 {
        return path.to_string_lossy().into_owned();
    }
    let shown = parts.read(r);
    if shown.as_os_str().is_empty() {
        return ".".to_owned();
    }
    let separator = std::path::MAIN_SEPARATOR;
    shown.to_string_lossy().replace(separator, "/")
}

/// Where a file operation acts, by the grant of its trait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// By name: the trait has no limit.
    Any,
    /// At the resolved path `target`, which is `entry` or below it.
    Under { entry: PathBuf, target: PathBuf },
    /// Nowhere. `follows` says whether where the last link leads is not
    /// covered, or the link itself.
    Refused { follows: bool },
}

impl Grants {
    /// A grant of these limits, with no package consent; a key given
    /// twice keeps its last limit. Path entries are absolute and resolved
    /// ([`resolve_path`]).
    #[must_use]
    pub fn with_limits(limits: impl IntoIterator<Item = (String, Limit)>) -> Grants {
        Grants {
            limits: limits.into_iter().collect(),
            ..Grants::default()
        }
    }

    /// A grant with no limit and this package consent.
    #[must_use]
    pub fn with_consent(consent: Consent) -> Grants {
        Grants {
            consent,
            ..Grants::default()
        }
    }

    /// Each limited trait and its limit, in key order.
    pub fn limits(&self) -> impl Iterator<Item = (&str, &Limit)> {
        self.limits.iter().map(|(k, l)| (k.as_str(), l))
    }

    /// The limit of a trait, or `None` for no limit.
    #[must_use]
    pub fn limit(&self, key: &str) -> Option<&Limit> {
        self.limits.get(key)
    }

    /// Whether a trait is not totally denied.
    #[must_use]
    pub fn allows(&self, key: &str) -> bool {
        self.limit(key) != Some(&Limit::Deny)
    }

    /// Whether the limit of `key` covers what `asks` asks about its entries.
    fn covers(&self, key: &str, asks: impl FnOnce(&[String]) -> bool) -> bool {
        match self.limit(key) {
            None => true,
            Some(Limit::Deny) => false,
            Some(Limit::Entries(entries)) => asks(entries),
        }
    }

    /// Where an operation under `key` on `path`, in the directory `cwd`,
    /// acts. `follow` says whether it follows a link at the last name.
    ///
    /// cost: with entries, one job and what it asks of the disk: one real path,
    /// or two for an operation on a link.
    #[must_use]
    pub fn reach(&self, key: &str, path: &Path, cwd: &Path, follow: bool) -> Reach {
        let entries = match self.limit(key) {
            None => return Reach::Any,
            Some(Limit::Deny) => return Reach::Refused { follows: true },
            Some(Limit::Entries(entries)) => entries,
        };
        let mut parts = Parts::default();
        let mut job = job(PLACE);
        job.u8(BY_TEXT);
        job.u8(u8::from(follow));
        job.len_of(entries);
        for entry in entries {
            parts.put(&mut job, Path::new(entry));
        }
        parts.put(&mut job, cwd);
        parts.put(&mut job, path);
        let answer = answer(&job.bytes, &mut |question| parts.disk(question));
        let r = &mut Reader::new(&answer);
        match r.u8() {
            2 => Reach::Under {
                entry: PathBuf::from(&entries[r.u32() as usize]),
                target: parts.read(r),
            },
            refused => Reach::Refused {
                follows: refused == 0,
            },
        }
    }

    /// Whether an `FsRead` or `FsWrite` grant covers `path`, relative to
    /// `cwd` when relative, and where it leads (`cli.cap.scope.path`).
    #[must_use]
    pub fn covers_path(&self, key: &str, path: &Path, cwd: &Path) -> bool {
        !matches!(self.reach(key, path, cwd, true), Reach::Refused { .. })
    }

    /// Whether an `Http` or `Net` grant covers `host` at `port`, or a lookup
    /// of it for none (`cli.cap.scope.host`, `cli.cap.scope.net`).
    #[must_use]
    pub fn covers_host(&self, key: &str, host: &str, port: Option<u16>) -> bool {
        self.covers(key, |entries| {
            let mut job = job(HOST);
            texts(&mut job, entries);
            job.str(host);
            job.u8(u8::from(port.is_some()));
            if let Some(port) = port {
                job.u32(port.into());
            }
            answer(&job.bytes, &mut nothing) == [1]
        })
    }

    /// Whether an `Env`, `Process` or `Sys` grant covers `name`
    /// (`cli.cap.scope.env`, `.process`, `.sys`).
    #[must_use]
    pub fn covers_name(&self, key: &str, name: &str) -> bool {
        self.covers(key, |entries| {
            if key == "Process" {
                return covered(key, entries, &[name]) == [1];
            }
            self.known(key, entries, &[name])[0]
        })
    }

    /// Whether the `Env` grant covers each of `names`, variables that are set.
    ///
    /// cost: one job at most.
    #[must_use]
    pub fn covers_variables(&self, names: &[&str]) -> Vec<bool> {
        match self.limit("Env") {
            None => vec![true; names.len()],
            Some(Limit::Deny) => vec![false; names.len()],
            Some(Limit::Entries(entries)) => self.known("Env", entries, names),
        }
    }

    /// [`covered`], which each name of `key` is asked once.
    fn known(&self, key: &str, entries: &[String], names: &[&str]) -> Vec<bool> {
        let place = |name: &str| format!("{key}.{name}");
        let mut known = (self.covered.lock()).unwrap_or_else(PoisonError::into_inner);
        let new: Vec<&str> = (names.iter().copied())
            .filter(|name| !known.contains_key(&place(name)))
            .collect();
        if !new.is_empty() {
            let found = covered(key, entries, &new);
            known.extend((new.iter().zip(found)).map(|(name, c)| (place(name), c == 1)));
        }
        names.iter().map(|name| known[&place(name)]).collect()
    }

    /// The address a server provider listens on, from the `HttpServer`
    /// grant and `port`, the text of `HD_SERVER_PORT` when it is set
    /// (`cli.cap.scope.server.*`). The Node host's twin is `listenAddress` in
    /// `host/core.ts`.
    ///
    /// cost: one job.
    ///
    /// # Errors
    /// There is no such address, or no entry covers it.
    pub fn listen_address(&self, port: Option<&str>) -> Result<SocketAddr, ListenRefusal> {
        let mut job = job(LISTEN);
        let limit = self.limit("HttpServer");
        job.u8(u8::from(limit.is_some()));
        match limit {
            None => {}
            // A total deny never reaches a provider call; it covers nothing.
            Some(Limit::Deny) => texts(&mut job, &[""; 0]),
            Some(Limit::Entries(entries)) => texts(&mut job, entries),
        }
        job.u8(u8::from(port.is_some()));
        if let Some(port) = port {
            job.str(port);
        }
        let mut ip = None;
        let answer = answer(&job.bytes, &mut |question| {
            ip = Reader::new(&question[1..]).str().parse::<IpAddr>().ok();
            vec![u8::from(ip.is_some())]
        });
        let r = &mut Reader::new(&answer);
        let (kind, address) = (r.u8(), r.str().to_owned());
        match (kind, ip) {
            (0, Some(ip)) => {
                let port = u16::try_from(r.u32()).expect("a port number");
                Ok(SocketAddr::new(ip, port))
            }
            (1, _) => Err(ListenRefusal::Listen {
                address,
                message: r.str().to_owned(),
            }),
            _ => Err(ListenRefusal::NotGranted(address)),
        }
    }
}

/// Whether one of `entries` covers each of `names`, a byte for each.
fn covered(key: &str, entries: &[String], names: &[&str]) -> Vec<u8> {
    let env = key == "Env";
    let mut job = job(NAMES);
    job.u8(u8::from(env));
    job.u8(u8::from(env && cfg!(windows)));
    texts(&mut job, entries);
    texts(&mut job, names);
    let found = answer(&job.bytes, &mut nothing);
    assert_eq!(found.len(), names.len(), "an answer for each name");
    found
}

/// Why a server provider has no address to listen on
/// (`cli.cap.scope.server.*`); each is the `ServerError` of the same name
/// that `start!` returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenRefusal {
    Listen { address: String, message: String },
    NotGranted(String),
}

/// The notice of a set variable that an `Env` grant does not cover
/// (`cli.cap.env.notice.text`); the host writes it once per name in a run
/// (`cli.cap.env.notice`).
#[must_use]
pub fn env_notice(name: &str) -> String {
    hd_host_abi::messages::env_notice(name)
}
