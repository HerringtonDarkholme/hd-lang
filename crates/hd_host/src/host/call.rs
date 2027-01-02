//! The one dispatch from an import to its provider. Each host trait's
//! provider has one entry point in its own module; this file only routes
//! to it, and checks the deadline before and after every call. Host
//! methods are matched on their `Trait`, so a trait the ABI model adds does
//! not compile until it is routed here.

use hd_engine::{Caller, Val};

use super::kind::Kind;
use super::reply::Ret;
use super::{Host, rt};
use crate::abi::{HostMethod, Trait};
#[cfg(feature = "compiler")]
use crate::testing;
use crate::{console, fs, process, profiles, sys, workers};

pub(crate) fn call(
    kind: Kind,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    caller.data().check_deadline()?;
    let result = match kind {
        Kind::Host { method, finish } => host(method, finish, caller, params)?,
        Kind::Fixture { method, finish } if crate::WHOLE => {
            profiles::call(method, finish, caller, params)?
        }
        Kind::Fixture { .. } => unreachable!("only hd links a method of hd's own"),
        Kind::Rt(import) => rt::rt(import, caller, params)?,
        Kind::Prim(import) => rt::prim(import, caller, params)?,
    };
    caller.data().check_deadline()?;
    Ok(result)
}

/// A host method of the ABI model: its one import, or its `.start`, or its
/// `.finish` when `finish`.
pub(crate) fn host(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    #[cfg(unix)]
    if crate::WHOLE && crate::served::serves(caller.data(), method) {
        return crate::served::call(method, finish, caller, params);
    }
    match method.trait_ {
        Trait::Console | Trait::ConsoleInput => console::call(method, finish, caller, params),
        Trait::Clock | Trait::Signals | Trait::Sys | Trait::Random | Trait::Args | Trait::Env => {
            sys::call(method, finish, caller, params)
        }
        Trait::FsRead | Trait::FsWrite if crate::FILES => fs::call(method, finish, caller, params),
        Trait::Process if crate::FILES => process::call(method, finish, caller, params),
        Trait::Workers | Trait::WorkerPort => workers::call(method, finish, caller, params),
        Trait::HttpServer if crate::request_clients::has(method.id) => {
            crate::request_clients::call(method, finish, caller, params)
        }
        Trait::Http | Trait::HttpServer | Trait::Net => {
            let network = caller.data().network;
            network.call(method, finish, caller, params)
        }
        #[cfg(feature = "compiler")]
        Trait::TestRunner | Trait::TestExecution | Trait::TestEngine => {
            testing::provider::call(method, caller, params)
        }
        #[cfg(not(feature = "compiler"))]
        Trait::TestRunner | Trait::TestExecution | Trait::TestEngine => {
            Err(super::misrouted(method))
        }
        Trait::FsRead | Trait::FsWrite | Trait::Process => Err(super::misrouted(method)),
    }
}
