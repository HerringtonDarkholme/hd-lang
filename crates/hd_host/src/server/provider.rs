//! `WireServer` dispatch over the existing reactor; returned providers reuse
//! ordinary Clock, Console and `WireHttp` methods with stable default handles.
use super::{
    CancelReason, Error, Limits, RequestEnd, RequestId, Server, WireIncoming, WireResponse,
};
use crate::abi::{self, HostMethod, Id, Trait};
use crate::codec::{Dec, Enc, Wire, encode};
use crate::host::offload::{finished, not_completed};
use crate::host::{Host, Ret, Stop, bytes, int_arg, usize_arg};
use crate::runtime::reactor::Done;
use hd_engine::{Caller, Val};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct State {
    server: Option<Server>,
    signal: Option<hd_run::signals::Subscription>,
}
impl State {
    pub(crate) fn close(&mut self) {
        self.signal.take();
        if let Some(server) = self.server.take() {
            server.close();
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.close();
    }
}

// Like the existing temporary-directory publication guard, native resources
// stay owned here until dispatch has written the complete guest reply.
pub(crate) struct Publication(Option<(Server, Option<RequestId>)>);
impl Publication {
    pub(crate) fn publish(mut self) {
        self.0.take();
    }
}
impl Drop for Publication {
    fn drop(&mut self) {
        if let Some((server, id)) = self.0.take() {
            if let Some(id) = id {
                server.finish(id, RequestEnd::Abandoned);
            } else {
                server.close();
            }
        }
    }
}
pub struct Reply {
    encoded: Enc,
    started: Option<Server>,
    publication: Option<Box<Publication>>,
}
impl Reply {
    fn value<T: Wire>(value: &T) -> Self {
        Self {
            encoded: encode(value),
            started: None,
            publication: None,
        }
    }
}
fn error(error: Error) -> abi::ServerError {
    match error {
        Error::Expired => abi::ServerError::Expired,
        Error::Listen { address, message } => abi::ServerError::Listen {
            address: address.to_string(),
            message,
        },
        Error::Other(message) => abi::ServerError::Other { message },
    }
}
fn result<T: Wire>(value: Result<T, Error>) -> Reply {
    Reply::value(&value.map_err(error))
}
fn id(value: &abi::RequestId) -> RequestId {
    RequestId {
        generation: value.generation,
        sequence: value.sequence,
    }
}
fn end(value: &abi::RequestEnd) -> RequestEnd {
    match value {
        abi::RequestEnd::Completed => RequestEnd::Completed,
        abi::RequestEnd::Failed => RequestEnd::Failed,
        abi::RequestEnd::Abandoned => RequestEnd::Abandoned,
    }
}
fn duration(value: &abi::Duration) -> Duration {
    Duration::from_nanos(u64::try_from(value.nanos).unwrap_or(0))
}
fn incoming(value: WireIncoming) -> abi::WireIncoming {
    let method = match value.request.method.as_str() {
        "GET" => abi::Method::Get,
        "POST" => abi::Method::Post,
        "PUT" => abi::Method::Put,
        "DELETE" => abi::Method::Delete,
        "PATCH" => abi::Method::Patch,
        "HEAD" => abi::Method::Head,
        "OPTIONS" => abi::Method::Options,
        _ => abi::Method::Other {
            name: value.request.method,
        },
    };
    abi::WireIncoming {
        id: abi::RequestId {
            generation: value.id.generation,
            sequence: value.id.sequence,
        },
        request: abi::WireRequest {
            method,
            url: value.request.url,
            headers: value.request.headers,
            body: value.request.body,
            redirects: 0,
            dns_servers: None,
            tls_roots: Vec::new(),
            tls_identity: None,
            connect_timeout: None,
            tls_handshake_timeout: None,
            response_header_timeout: None,
            body_read_timeout: None,
        },
        more: value.more,
        client_address: value.client_address,
        budget: abi::Duration {
            nanos: i64::try_from(value.budget.as_nanos()).unwrap_or(i64::MAX),
        },
        scoped: false,
    }
}
fn root(method: Id) -> Option<Id> {
    Some(match method {
        Id::HttpServerHttpSend => Id::HttpSend,
        Id::HttpServerClockNow => Id::ClockNow,
        Id::HttpServerClockMonotonic => Id::ClockMonotonic,
        Id::HttpServerClockSleep => Id::ClockSleep,
        Id::HttpServerConsoleWriteSync => Id::ConsoleWriteSync,
        Id::HttpServerConsoleWriteErrorSync => Id::ConsoleWriteErrorSync,
        Id::HttpServerConsoleStdout => Id::ConsoleStdout,
        Id::HttpServerConsoleStderr => Id::ConsoleStderr,
        Id::HttpServerConsoleIsTerminal => Id::ConsoleIsTerminal,
        Id::HttpServerConsoleTerminalSize => Id::ConsoleTerminalSize,
        _ => return None,
    })
}
/// Whether `method` is of what a request hands out: the program's own providers.
#[cfg(unix)]
pub(crate) fn is_hosts(method: Id) -> bool {
    let clients = [
        Id::HttpServerClient,
        Id::HttpServerClock,
        Id::HttpServerConsole,
    ];
    root(method).is_some() || clients.contains(&method)
}
fn ordinary(
    method: &'static HostMethod,
    root: Id,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    // Id and METHODS share the generator's row order: cost: O(1).
    let original = abi::METHODS
        .get(root as usize)
        .filter(|m| m.id == root)
        .ok_or_else(|| Stop::Internal("returned provider has no root method".into()))?;
    let params = if finish {
        params
    } else {
        if int_arg(params, 0)? != 1 {
            return Err(Stop::Contract("invalid default provider handle".into()).into());
        }
        &params[1..]
    };
    match original.trait_ {
        #[cfg(unix)]
        Trait::Http if crate::served::serves(caller.data(), original) => {
            crate::served::call(original, finish, caller, params)
        }
        Trait::Http => crate::http::call(original, finish, caller, params),
        Trait::Clock => crate::sys::call(original, finish, caller, params),
        Trait::Console => crate::console::call(original, finish, caller, params),
        _ => Err(crate::host::misrouted(method)),
    }
}
enum Call {
    Accept,
    Read(RequestId, usize),
    Respond(RequestId, WireResponse, bool),
    Write(RequestId, Vec<u8>),
    Cancelled(RequestId),
}

pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if let Some(root) = root(method.id) {
        return ordinary(method, root, finish, caller, params);
    }
    if finish {
        let Done::Server(mut reply) = finished(caller, params)? else {
            return Err(not_completed());
        };
        if let Some(server) = reply.started.take() {
            let stopping = server.clone();
            let signal = caller
                .data()
                .reactor
                .terminate(move || stopping.stop())
                .map_err(Stop::Internal)?;
            caller.data_mut().server.server = Some(server);
            caller.data_mut().server.signal = Some(signal);
        }
        let mut ret = Ret::encoded(reply.encoded);
        ret.server = reply.publication.take();
        return Ok(ret);
    }
    if !caller.data().grants.allows("HttpServer") {
        return Err(Stop::Contract("capability not granted: HttpServer".into()).into());
    }
    let offset = usize::from(method.id == Id::HttpServerRead);
    let buffer = if method.id == Id::HttpServerAccept {
        Vec::new()
    } else {
        bytes(caller, params, offset)?
    };
    let mut dec = Dec::new(&buffer);
    if matches!(
        method.id,
        Id::HttpServerClient | Id::HttpServerClock | Id::HttpServerConsole
    ) {
        let _ = abi::RequestId::dec(&mut dec)?;
        return Ok(Ret::value(&1u32));
    }
    if method.id == Id::HttpServerStart {
        let limits = abi::ServerLimits::dec(&mut dec)?;
        if caller.data().server.server.is_some() {
            return Ret::ready(encode(&Err::<(), _>(abi::ServerError::Other {
                message: "server already started".into(),
            })));
        }
        if [
            &limits.deadline,
            &limits.cleanup,
            &limits.after,
            &limits.drain,
        ]
        .iter()
        .any(|d| d.nanos < 0)
        {
            return Ret::ready(encode(&Err::<(), _>(abi::ServerError::Other {
                message: "invalid server limits".into(),
            })));
        }
        // cli.cap.scope.server.*: the grant and HD_SERVER_PORT pick the address.
        let port = caller.data().env_overlay.get("HD_SERVER_PORT");
        let address = match caller.data().grants.listen_address(port.as_deref()) {
            Ok(address) => address,
            Err(refusal) => {
                return Ret::ready(encode(&Err::<(), _>(match refusal {
                    hd_run::ListenRefusal::Listen { address, message } => {
                        abi::ServerError::Listen {
                            address,
                            message: message.into(),
                        }
                    }
                    hd_run::ListenRefusal::NotGranted(address) => {
                        abi::ServerError::NotGranted { address }
                    }
                })));
            }
        };
        let job = async move {
            let native = Limits {
                concurrency: limits.concurrency,
                deadline: duration(&limits.deadline),
                cleanup: duration(&limits.cleanup),
                after: duration(&limits.after),
                drain: duration(&limits.drain),
                body: limits.body,
                headers: limits.headers,
            };
            let reply = match Server::start(address, native) {
                Ok(server) => {
                    let mut effective = limits;
                    effective.concurrency = effective.concurrency.max(1);
                    Reply {
                        encoded: encode(&Ok::<_, abi::ServerError>(effective)),
                        publication: Some(Box::new(Publication(Some((server.clone(), None))))),
                        started: Some(server),
                    }
                }
                Err(error) => result::<abi::ServerLimits>(Err(error)),
            };
            Done::Server(reply)
        };
        return offload(caller, job);
    }
    let server = caller.data().server.server.clone();
    if method.id == Id::HttpServerFinish {
        let request = id(&abi::RequestId::dec(&mut dec)?);
        let end = end(&abi::RequestEnd::dec(&mut dec)?);
        if let Some(server) = server {
            server.finish(request, end);
        }
        return Ok(Ret::void());
    }
    // Decode while borrowed from the guest; only owned input crosses to hd-io.

    let call = match method.id {
        Id::HttpServerAccept => Call::Accept,
        Id::HttpServerRead => {
            Call::Read(id(&abi::RequestId::dec(&mut dec)?), usize_arg(params, 0)?)
        }
        Id::HttpServerRespond => {
            let id = id(&abi::RequestId::dec(&mut dec)?);
            let head = abi::WireResponse::dec(&mut dec)?;
            Call::Respond(
                id,
                WireResponse {
                    status: head.status,
                    headers: head.headers,
                    body: head.body,
                },
                bool::dec(&mut dec)?,
            )
        }
        Id::HttpServerWrite => Call::Write(
            id(&abi::RequestId::dec(&mut dec)?),
            Vec::<u8>::dec(&mut dec)?,
        ),
        Id::HttpServerCancelled => Call::Cancelled(id(&abi::RequestId::dec(&mut dec)?)),
        _ => return Err(crate::host::misrouted(method)),
    };
    let Some(server) = server else {
        if method.id == Id::HttpServerCancelled {
            return Ret::ready(encode(&abi::CancelReason::Stopping));
        }
        return Ret::ready(encode(&Err::<(), _>(abi::ServerError::Closed)));
    };
    offload(caller, async move {
        let reply = match call {
            Call::Accept => match server.accept().await {
                Ok(Some(value)) => {
                    let id = value.id;
                    let mut reply = result(Ok(Some(incoming(value))));
                    reply.publication = Some(Box::new(Publication(Some((server, Some(id))))));
                    reply
                }
                other => result(other.map(|value| value.map(incoming))),
            },
            Call::Read(id, max) => result(server.read(id, max).await),
            Call::Respond(id, head, more) => result(server.respond(id, head, more).await),
            Call::Write(id, bytes) => result(server.write(id, bytes).await),
            Call::Cancelled(id) => Reply::value(&match server.cancelled(id).await {
                CancelReason::Disconnected => abi::CancelReason::Disconnected,
                CancelReason::Deadline => abi::CancelReason::Deadline,
                CancelReason::Stopping => abi::CancelReason::Stopping,
            }),
        };
        Done::Server(reply)
    })
}
fn offload(
    caller: &mut Caller<'_, Host>,
    job: impl std::future::Future<Output = Done> + Send + 'static,
) -> hd_engine::Result<Ret> {
    caller
        .data_mut()
        .reactor
        .offload(job)
        .map(|handle| Ret::pair(1, handle))
        .map_err(|error| Stop::Internal(error).into())
}
