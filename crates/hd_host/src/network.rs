//! The providers that reach the network, `Http`, `HttpServer` and `Net`, as
//! a value that an executable's `main` passes to each run.
//!
//! On Linux and macOS they are hd's (`lib/std`), over five functions for TLS
//! (`hd_engine::os::tls`), and this only says whether a program uses them: a static
//! executable opens no library, and on macOS those functions are rustls, which is large.
//!
//! On Windows they are Rust's and hold more than half of the runtime's machine code: TLS, its
//! certificates and curves, an HTTP client and an HTTP server. Nothing else
//! names them, so the linker leaves them out of an executable that passes
//! [`Network::NONE`], with no second build of this crate. Go's linker drops
//! what no reachable code names in the same way; hd's runtime is built before
//! the program is known, so `hd build` picks one of two
//! (`selfhost/src/unified/executables.hd`).

use hd_engine::{Caller, Val};

use crate::abi::HostMethod;
#[cfg(windows)]
use crate::abi::Trait;
use crate::host::{Host, Ret, Stop};

type Call = fn(&'static HostMethod, bool, &mut Caller<'_, Host>, &[Val]) -> hd_engine::Result<Ret>;

/// Whether a run has the network's providers, and where they are.
///
/// [`Network::NONE`] has functions too. As the `None` of an `Option` it left them undefined,
/// and LLVM then takes what [`Network::ALL`] has for the only value there is (`IPSCCP`), so
/// that every executable held TLS.
#[derive(Clone, Copy)]
pub struct Network {
    /// Serves the calls of the three.
    call: Call,
    /// Gives programs the functions for TLS.
    offer: fn(),
}

impl Network {
    /// The providers of `Http`, `HttpServer` and `Net`.
    pub const ALL: Self = Self {
        call: route,
        offer: hd_engine::os::tls::offer,
    };
    /// None of them: for a program that imports none
    /// (`needs_of` of `selfhost/src/unified/executables.hd`).
    pub const NONE: Self = Self {
        call: absent,
        offer: || (),
    };

    /// Gives the program of a run the functions for TLS.
    pub(crate) fn offer(self) {
        (self.offer)();
    }

    /// A call of one of the three, which a program without them never makes:
    /// `hd build` gave it this runtime for its imports.
    pub(crate) fn call(
        self,
        method: &'static HostMethod,
        finish: bool,
        caller: &mut Caller<'_, Host>,
        params: &[Val],
    ) -> hd_engine::Result<Ret> {
        (self.call)(method, finish, caller, params)
    }
}

/// The plain choice: what runs any program has them.
impl Default for Network {
    fn default() -> Self {
        Self::ALL
    }
}

/// Serves none of them.
fn absent(
    method: &'static HostMethod,
    _finish: bool,
    _caller: &mut Caller<'_, Host>,
    _params: &[Val],
) -> hd_engine::Result<Ret> {
    Err(Stop::Internal(format!(
        "this executable's runtime has no network, which `{}` `{}` needs",
        method.trait_.module(),
        method.name
    ))
    .into())
}

#[cfg(windows)]
fn route(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    match method.trait_ {
        Trait::Http => crate::http::call(method, finish, caller, params),
        Trait::HttpServer => crate::server::provider::call(method, finish, caller, params),
        Trait::Net => crate::net::call(method, finish, caller, params),
        _ => Err(crate::host::misrouted(method)),
    }
}

/// The providers of Linux and macOS are hd's. A run that may not call the system
/// itself needs a program that does, which `hd` offers and another process may not.
#[cfg(not(windows))]
fn route(
    method: &'static HostMethod,
    _finish: bool,
    _caller: &mut Caller<'_, Host>,
    _params: &[Val],
) -> hd_engine::Result<Ret> {
    Err(unserved(method))
}

/// A call that only the serving program makes, in a process that offers none.
#[cfg(not(windows))]
pub(crate) fn unserved(method: &HostMethod) -> hd_engine::Error {
    Stop::Internal(format!(
        "this process offers no program that serves `{}` `{}`",
        method.trait_.module(),
        method.name
    ))
    .into()
}
