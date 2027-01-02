//! Explicit conformance fixture providers, never enabled by the default host.
//! Their boundary values match `host/profiles.ts`. The `tick`,
//! `pending-tick`, `disposed-file` and `pending-gate` providers follow the
//! spec's Runtime Profiles (`spec/conformance/README.md`) too. `call` is their provider;
//! `State` is one instance's fixture state.

use std::collections::BTreeMap;

use hd_engine::{Caller, Val};

use crate::codec::Enc;
use crate::host::{Host, Ret, Stop, handle, int_arg};
use crate::runtime::reactor::Work;

/// An explicitly selected conformance fixture runtime profile.
/// These providers are for fixtures, not additional default capabilities.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RuntimeProfile {
    #[default]
    Default,
    MisbehavingHost,
    RawCharacterHost,
    SpecialFloatHost,
    SerdeVault,
    Tick,
    PendingTick,
    DisposedFile,
    PendingGate,
}

impl RuntimeProfile {
    /// Resolves the Node fixture profile name, or the ordinary default host.
    pub fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "default" => Ok(Self::Default),
            "misbehaving-host" => Ok(Self::MisbehavingHost),
            "raw-character-host" => Ok(Self::RawCharacterHost),
            "special-float-host" => Ok(Self::SpecialFloatHost),
            "serde-vault" => Ok(Self::SerdeVault),
            "tick" => Ok(Self::Tick),
            "pending-tick" => Ok(Self::PendingTick),
            "disposed-file" => Ok(Self::DisposedFile),
            "pending-gate" => Ok(Self::PendingGate),
            _ => Err(format!("no runtime profile named {name}")),
        }
    }

    pub(crate) fn method(self, module: &str, name: &str) -> Option<Method> {
        self.find(module, name)
            .and_then(|(method, finish)| finish.is_none().then_some(method))
    }

    /// A suspending fixture call: the logical method and whether it is the
    /// `.finish` half of its `.start`/`.finish` pair.
    pub(crate) fn waiting(self, module: &str, name: &str) -> Option<(Method, bool)> {
        self.find(module, name)
            .and_then(|(method, finish)| Some((method, finish?)))
    }

    fn find(self, module: &str, name: &str) -> Option<(Method, Option<bool>)> {
        FIXTURES
            .iter()
            .find(|f| f.0 == self && f.1 == module && f.2 == name)
            .map(|f| (f.3, f.4))
    }

    /// The module and name of each fixture import of this profile.
    #[cfg(feature = "testing")]
    pub(crate) fn imports(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        FIXTURES
            .iter()
            .filter(move |f| f.0 == self)
            .map(|f| (f.1, f.2))
    }
}

/// Each fixture import: its profile, module and name, its method, and,
/// for half of a `.start`/`.finish` pair, whether it is the `.finish`.
#[rustfmt::skip]
const FIXTURES: [(RuntimeProfile, &str, &str, Method, Option<bool>); 15] = {
    use RuntimeProfile as P;
    [
        (P::MisbehavingHost, "hd:Gauge", "level", Method::GaugeLevel, None),
        (P::RawCharacterHost, "hd:CharSource", "character", Method::Character, None),
        (P::SpecialFloatHost, "hd:Sensor", "reading", Method::SensorReading, None),
        (P::SerdeVault, "hd:Vault", "keep", Method::VaultKeep, None),
        (P::DisposedFile, "hd:FileHandle", "close", Method::FileHandleClose, None),
        (P::DisposedFile, "hd:Files", "open.start", Method::FilesOpen, Some(false)),
        (P::DisposedFile, "hd:Files", "open.finish", Method::FilesOpen, Some(true)),
        (P::DisposedFile, "hd:FileHandle", "read.start", Method::FileHandleRead, Some(false)),
        (P::DisposedFile, "hd:FileHandle", "read.finish", Method::FileHandleRead, Some(true)),
        (P::Tick, "hd:Tick", "tick.start", Method::TickNow, Some(false)),
        (P::Tick, "hd:Tick", "tick.finish", Method::TickNow, Some(true)),
        (P::PendingTick, "hd:Tick", "tick.start", Method::TickPending, Some(false)),
        (P::PendingTick, "hd:Tick", "tick.finish", Method::TickPending, Some(true)),
        (P::PendingGate, "hd:Gate", "wait.start", Method::GateWait, Some(false)),
        (P::PendingGate, "hd:Gate", "wait.finish", Method::GateWait, Some(true)),
    ]
};

/// The `(module, name)` of a fixture import, for error reporting without
/// retaining per-import strings on the happy path.
pub(crate) fn import_name(method: Method, finish: bool) -> (&'static str, &'static str) {
    FIXTURES
        .iter()
        .find(|f| f.3 == method && f.4.unwrap_or(false) == finish)
        .map_or(("hd:fixture", ""), |f| (f.1, f.2))
}

/// A fixture method's one call, or its `.start`, or its `.finish` when
/// `finish`. A waiting method's `.start` completes during the call
/// (`tick`), or is a reactor operation that completes at its next poll
/// (`pending-tick`, `disposed-file`) or never (`pending-gate`), and its
/// `.finish` decides the result from the instance's `State`.
pub(crate) fn call(
    method: Method,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        let h = handle(int_arg(params, 0)?);
        let Some(op) = caller.data_mut().reactor.remove(h) else {
            return Err(
                Stop::Contract("a finish of an operation that is not pending".into()).into(),
            );
        };
        let bytes = match (method, op.work) {
            (Method::TickPending, Work::FixtureOpen) => return Ok(Ret::int(0)),
            (Method::FilesOpen, Work::FixtureOpen) => {
                let id = caller.data_mut().fixture.open_file();
                let mut encoded = Enc::default();
                encoded.leb(u64::try_from(id).unwrap_or(u64::MAX));
                encoded.into_bytes()
            }
            (Method::FileHandleRead, Work::FixtureRead { file }) => caller
                .data_mut()
                .fixture
                .read_file(file)
                .map_err(Stop::Contract)?,
            _ => {
                return Err(Stop::Contract(
                    "a finish of an operation that is not completed".into(),
                )
                .into());
            }
        };
        return Ok(Ret::bytes(bytes));
    }
    Ok(match method {
        Method::FilesOpen => Ret::pair(1, caller.data_mut().reactor.fixture_open()),
        Method::FileHandleRead => {
            let file = handle(int_arg(params, 0)?);
            Ret::pair(1, caller.data_mut().reactor.fixture_read(file))
        }
        Method::FileHandleClose => {
            let file = handle(int_arg(params, 0)?);
            Ret::bytes(
                caller
                    .data_mut()
                    .fixture
                    .close_file(file)
                    .map_err(Stop::Contract)?,
            )
        }
        Method::GateWait => Ret::pair(1, caller.data_mut().reactor.gate()),
        Method::TickNow => Ret::pair(0, 0),
        Method::TickPending => Ret::pair(1, caller.data_mut().reactor.fixture_open()),
        // Each gives back the bytes of its argument, as they are encoded.
        Method::VaultKeep | Method::Character if caller.data().is_native_memory() => {
            let data = crate::host::bytes(caller, params, 0)?;
            Ret::bytes(data)
        }
        Method::GaugeLevel | Method::Character | Method::SensorReading | Method::VaultKeep => {
            let length = if matches!(method, Method::VaultKeep | Method::Character) {
                int_arg(params, 0)?
            } else {
                0
            };
            match caller.data_mut().fixture.call(method, length) {
                Reply::Encoded(encoded) => Ret::encoded(encoded),
                Reply::EchoLength(length) => Ret::int(length),
            }
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    GaugeLevel,
    Character,
    SensorReading,
    VaultKeep,
    FilesOpen,
    FileHandleRead,
    FileHandleClose,
    GateWait,
    TickNow,
    TickPending,
}

impl Method {
    /// Whether the method runs as a `.start`/`.finish` pair rather than one
    /// call.
    pub(crate) fn is_waiting(self) -> bool {
        !matches!(
            self,
            Method::GaugeLevel
                | Method::Character
                | Method::SensorReading
                | Method::VaultKeep
                | Method::FileHandleClose
        )
    }
}

pub(crate) enum Reply {
    Encoded(Enc),
    EchoLength(i64),
}

/// Provider state belongs to one instance, including on a shared engine.
#[derive(Default)]
pub(crate) struct State {
    readings: u8,
    /// `disposed-file` handles by number: whether each is still open.
    files: BTreeMap<i32, bool>,
    next_file: i32,
}

impl State {
    /// A fresh open `disposed-file` handle number, never reused.
    pub(crate) fn open_file(&mut self) -> i32 {
        self.next_file = self.next_file.wrapping_add(1);
        if self.next_file == 0 {
            self.next_file = 1;
        }
        self.files.insert(self.next_file, true);
        self.next_file
    }

    /// `read!` of the handle: `.Ok("")` while open, `.Err(Closed)` after
    /// its close. An unknown number is a guest bug.
    pub(crate) fn read_file(&self, file: i32) -> Result<Vec<u8>, String> {
        match self.files.get(&file) {
            Some(true) => {
                let mut encoded = Enc::default();
                encoded.leb(0).str("");
                Ok(encoded.into_bytes())
            }
            Some(false) => Ok(disposed()),
            None => Err(format!("no disposed-file handle numbered {file}")),
        }
    }

    /// `close` of the handle: `.Ok(())` once, `.Err(Closed)` after.
    pub(crate) fn close_file(&mut self, file: i32) -> Result<Vec<u8>, String> {
        match self.files.get_mut(&file) {
            Some(open @ true) => {
                *open = false;
                let mut encoded = Enc::default();
                encoded.leb(0);
                Ok(encoded.into_bytes())
            }
            Some(false) => Ok(disposed()),
            None => Err(format!("no disposed-file handle numbered {file}")),
        }
    }
}

/// `.Err(E.Closed)`: `Err` is variant 1, and `Closed` is variant 1 of the
/// fixture's error enum `E`, crossed as unsigned LEB128 like every
/// `Result` error (`fs::api`).
fn disposed() -> Vec<u8> {
    let mut encoded = Enc::default();
    encoded.leb(1).leb(1);
    encoded.into_bytes()
}

impl State {
    pub(crate) fn call(&mut self, method: Method, length: i64) -> Reply {
        let mut encoded = Enc::default();
        match method {
            Method::GaugeLevel => {
                encoded.leb(300);
            }
            Method::SensorReading => {
                let value = match self.readings {
                    0 => f64::NAN,
                    1 => f64::INFINITY,
                    _ => -0.0,
                };
                self.readings = self.readings.saturating_add(1);
                encoded.f64(value);
            }
            // Node returns len unchanged, even when it is negative or past
            // memory. The generated guest decoder enforces its boundary;
            // this deliberately transparent provider does not read or copy it.
            Method::VaultKeep | Method::Character => return Reply::EchoLength(length),
            Method::FilesOpen
            | Method::FileHandleRead
            | Method::GateWait
            | Method::TickNow
            | Method::TickPending => {
                unreachable!("waiting fixture methods run as .start/.finish, never one call")
            }
            Method::FileHandleClose => {
                unreachable!("`close` takes its handle number, so `call` runs it")
            }
        }
        Reply::Encoded(encoded)
    }
}
