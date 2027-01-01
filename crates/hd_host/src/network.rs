//! The providers that reach the network, `Http`, `HttpServer` and `Net`, as
//! a value that an executable's `main` passes to each run.
//!
//! They hold more than half of the runtime's machine code: TLS, its
//! certificates and curves, an HTTP client and an HTTP server. Nothing else
//! names them, so the linker leaves them out of an executable that passes
//! [`Network::NONE`], with no second build of this crate. Go's linker drops
//! what no reachable code names in the same way; hd's runtime is built before
//! the program is known, so `hd build` picks one of two (`standalone.rs`).

use hd_engine::{Caller, Val};

use crate::abi::{HostMethod, Trait};
use crate::host::{Host, Ret, Stop, misrouted};

type Call = fn(&'static HostMethod, bool, &mut Caller<'_, Host>, &[Val]) -> hd_engine::Result<Ret>;

/// Whether a run has the network's providers, and where they are.
#[derive(Clone, Copy)]
pub struct Network(Option<Call>);

impl Network {
    /// The providers of `Http`, `HttpServer` and `Net`.
    pub const ALL: Self = Self(Some(route));
    /// None of them: for a program that imports none ([`Network::is_used`]).
    pub const NONE: Self = Self(None);

    /// Whether a program with these imports, each a module and a name, needs
    /// [`Network::ALL`].
    #[must_use]
    pub fn is_used(imports: &[(String, String)]) -> bool {
        let traits = [Trait::Http, Trait::HttpServer, Trait::Net];
        imports
            .iter()
            .any(|(module, _)| traits.iter().any(|t| t.module() == module))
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
        let call = self.0.ok_or_else(|| {
            Stop::Internal(format!(
                "this executable's runtime has no network, which `{}` `{}` needs",
                method.trait_.module(),
                method.name
            ))
        })?;
        call(method, finish, caller, params)
    }
}

/// The plain choice: what runs any program has them.
impl Default for Network {
    fn default() -> Self {
        Self::ALL
    }
}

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
        _ => Err(misrouted(method)),
    }
}
