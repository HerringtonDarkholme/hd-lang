//! TLS by rustls, with the functions of `tls.h` and the root certificates of Mozilla. It is
//! what macOS has: its own library for a socket that the caller holds, Secure Transport,
//! ends at TLS 1.2, which is why curl gave it up too. The feature `tls-rustls` takes it on
//! Linux, where `tests/tls.rs` then tests it.
//!
//! Cost: a record is copied once more than by a library that writes to the socket itself.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::{Error as IoError, ErrorKind, Read, Write};
use std::sync::{Arc, Mutex, PoisonError};

use rustls::client::Resumption;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::NoServerSessionStorage;
use rustls::{
    AlertDescription, CertificateError, ClientConfig, ClientConnection, Connection, Error,
    PeerMisbehaved, RootCertStore, ServerConfig, ServerConnection,
};

// The codes of `tls.h`.
const WANT_READ: i64 = -1;
const WANT_WRITE: i64 = -2;
const TRUNCATED: i64 = -3;
const BAD_HOST: i64 = -5;
const BAD_ROOTS: i64 = -6;
const BAD_IDENTITY: i64 = -7;
const UNTRUSTED: i64 = -8;
const EXPIRED: i64 = -9;
const WRONG_HOST: i64 = -10;
const REJECTED: i64 = -11;
const NO_PROTOCOL: i64 = -12;
const PROTOCOL: i64 = -13;
const SOCKET: i64 = -4096;

/// The most that one write takes: a record.
const RECORD: usize = 16384;

/// The caller's socket, which is not blocking.
struct Socket(libc::c_int);

fn moved(got: isize) -> std::io::Result<usize> {
    usize::try_from(got).map_err(|_| IoError::last_os_error())
}

impl Read for Socket {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        // SAFETY: `to` has its length, and the caller keeps the socket open.
        moved(unsafe { libc::recv(self.0, to.as_mut_ptr().cast(), to.len(), 0) })
    }
}

impl Write for Socket {
    fn write(&mut self, from: &[u8]) -> std::io::Result<usize> {
        // A socket of macOS has `SO_NOSIGPIPE` for this.
        #[cfg(target_os = "macos")]
        const QUIET: libc::c_int = 0;
        #[cfg(not(target_os = "macos"))]
        const QUIET: libc::c_int = libc::MSG_NOSIGNAL;
        // SAFETY: as in `read`.
        moved(unsafe { libc::send(self.0, from.as_ptr().cast(), from.len(), QUIET) })
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// An `hd_tls`.
struct Tls {
    socket: Socket,
    /// None if it failed before there was one.
    connection: Option<Connection>,
    /// The protocols that a client offers, as `hd_tls_connect` takes them.
    alpn: Vec<u8>,
    /// Whether the handshake is done and sent.
    ready: bool,
    /// How many of the caller's bytes are in the connection but not all on their way.
    taken: usize,
    /// The code of the failure, which stays, or 0.
    failed: i64,
}

/// How many, for the caller.
fn number(of: usize) -> i64 {
    // ruled out: it is the length of something in memory.
    i64::try_from(of).unwrap_or(i64::MAX)
}

/// What an error of the connection means.
fn code(error: &Error) -> i64 {
    match error {
        Error::NoApplicationProtocol
        | Error::AlertReceived(AlertDescription::NoApplicationProtocol)
        | Error::PeerMisbehaved(PeerMisbehaved::SelectedUnofferedApplicationProtocol) => {
            NO_PROTOCOL
        }
        Error::InvalidCertificate(why) => match why {
            CertificateError::UnknownIssuer => UNTRUSTED,
            CertificateError::Expired
            | CertificateError::ExpiredContext { .. }
            | CertificateError::NotValidYet
            | CertificateError::NotValidYetContext { .. } => EXPIRED,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                WRONG_HOST
            }
            _ => REJECTED,
        },
        _ => PROTOCOL,
    }
}

/// What an error of the socket means: to wait, as `wait` says, or the end.
fn of_socket(error: &IoError, wait: i64) -> i64 {
    match error.kind() {
        ErrorKind::WouldBlock => wait,
        _ => SOCKET - i64::from(error.raw_os_error().unwrap_or(0)),
    }
}

/// Sends what `connection` has to send.
fn send(connection: &mut Connection, socket: &mut Socket) -> Result<(), i64> {
    while connection.wants_write() {
        match connection.write_tls(socket) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(of_socket(&error, WANT_WRITE)),
        }
    }
    Ok(())
}

/// Takes what the socket has: false once the peer sends no more.
fn receive(connection: &mut Connection, socket: &mut Socket) -> Result<bool, i64> {
    let got = loop {
        match connection.read_tls(socket) {
            Ok(got) => break got,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(of_socket(&error, WANT_READ)),
        }
    };
    if let Err(error) = connection.process_new_packets() {
        // The peer hears why, if the socket takes that now.
        let _ = send(connection, socket);
        return Err(code(&error));
    }
    Ok(got > 0)
}

/// Goes on with the handshake until it is done.
fn handshake(connection: &mut Connection, socket: &mut Socket) -> Result<(), i64> {
    loop {
        send(connection, socket)?;
        if !connection.is_handshaking() {
            return Ok(());
        }
        if !receive(connection, socket)? {
            return Err(TRUNCATED);
        }
    }
}

impl Tls {
    /// The answer of `step`, which has a connection whose handshake is done.
    fn with(
        &mut self,
        step: impl FnOnce(&mut Connection, &mut Socket, &mut usize) -> Result<i64, i64>,
    ) -> i64 {
        let (Some(connection), 0) = (&mut self.connection, self.failed) else {
            return self.failed;
        };
        let socket = &mut self.socket;
        let done = if self.ready {
            Ok(())
        } else {
            handshake(connection, socket)
        };
        self.ready = done.is_ok();
        match done.and_then(|()| step(connection, socket, &mut self.taken)) {
            Ok(got) => got,
            Err(wait @ (WANT_READ | WANT_WRITE)) => wait,
            Err(failed) => {
                self.failed = failed;
                failed
            }
        }
    }

    fn read(&mut self, to: &mut [u8]) -> i64 {
        self.with(|connection, socket, _| {
            loop {
                match connection.reader().read(to) {
                    Ok(got) => return Ok(number(got)),
                    Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
                        return Err(TRUNCATED);
                    }
                    // It has no more bytes.
                    Err(_) => {}
                }
                // An answer to what came, such as new keys. A write sends the rest.
                match send(connection, socket) {
                    Ok(()) | Err(WANT_WRITE) => {}
                    Err(failed) => return Err(failed),
                }
                // At the end, the next read above says which one it is.
                receive(connection, socket)?;
            }
        })
    }

    fn write(&mut self, from: &[u8]) -> i64 {
        self.with(|connection, socket, taken| {
            if *taken == 0 {
                send(connection, socket)?;
                let record = &from[..from.len().min(RECORD)];
                // ruled out: a write into memory fails only without room for a byte of it,
                // and all that it had is sent.
                *taken = connection.writer().write(record).unwrap_or(0);
            }
            send(connection, socket)?;
            Ok(number(std::mem::take(taken)))
        })
    }

    /// The place of the chosen protocol in what was offered, from 1, or 0 for none.
    fn protocol(&mut self) -> i64 {
        let alpn = std::mem::take(&mut self.alpn);
        let place = self.with(|connection, _, _| match connection.alpn_protocol() {
            None => Ok(0),
            Some(chosen) => protocols(&alpn)
                .position(|name| name == chosen)
                .map_or(Err(NO_PROTOCOL), |at| Ok(number(at + 1))),
        });
        self.alpn = alpn;
        place
    }
}

/// The names in `alpn`, each after a byte with its length.
fn protocols(mut alpn: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let (len, rest) = alpn.split_first()?;
        let (name, rest) = rest.split_at_checked(usize::from(*len))?;
        alpn = rest;
        Some(name)
    })
}

// --- Configurations ---

/// What one is made of, each as PEM but for the protocols.
#[derive(Clone, Copy, PartialEq)]
struct From<'a> {
    server: bool,
    alpn: &'a [u8],
    /// That a client trusts beside Mozilla's, or empty.
    roots: &'a [u8],
    /// This side's own; a client may have neither.
    cert: &'a [u8],
    key: &'a [u8],
}

#[derive(Clone)]
enum Config {
    Client(Arc<ClientConfig>),
    Server(Arc<ServerConfig>),
}

/// One that was made, and the bytes of what it was made of.
struct Kept {
    of: Config,
    server: bool,
    parts: [Vec<u8>; 4],
}

impl Kept {
    fn from(&self) -> From<'_> {
        let [alpn, roots, cert, key] = &self.parts;
        let server = self.server;
        From {
            server,
            alpn,
            roots,
            cert,
            key,
        }
    }
}

impl Drop for Kept {
    /// Leaves no copy of the key, as rustls leaves none.
    fn drop(&mut self) {
        for byte in &mut self.parts[3] {
            // SAFETY: it is a byte of the list. A plain store may be left out.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

/// The configuration for `from`, of the last few distinct ones, the last used first: to
/// read a key takes longer than all else before the handshake, and a server has one for
/// all connections.
///
/// cost: one comparison of the bytes, and only with those of the same length.
fn config(from: &From<'_>) -> Result<Config, i64> {
    const COUNT: usize = 8;
    static KEPT: Mutex<VecDeque<Kept>> = Mutex::new(VecDeque::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let found = kept.iter().position(|one| one.from() == *from);
    let one = if let Some(one) = found.and_then(|at| kept.remove(at)) {
        one
    } else {
        kept.truncate(COUNT - 1);
        Kept {
            of: new_config(from)?,
            server: from.server,
            parts: [from.alpn, from.roots, from.cert, from.key].map(<[u8]>::to_vec),
        }
    };
    let of = one.of.clone();
    kept.push_front(one);
    Ok(of)
}

/// The certificates of `pem`, of which there is at least one.
fn certificates(pem: &[u8]) -> Option<Vec<CertificateDer<'static>>> {
    let all: Vec<_> = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<_, _>>()
        .ok()?;
    (!all.is_empty()).then_some(all)
}

fn new_config(from: &From<'_>) -> Result<Config, i64> {
    // ring has no key exchange that a quantum computer cannot break, for which rustls
    // prefers aws-lc. That one needs CMake to build.
    #[expect(
        deprecated,
        reason = "the provider that builds with a C compiler alone"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let identity = || {
        let chain = certificates(from.cert)?;
        Some((chain, PrivateKeyDer::from_pem_slice(from.key).ok()?))
    };
    let alpn_protocols = protocols(from.alpn).map(<[u8]>::to_vec).collect();
    if from.server {
        let (chain, key) = identity().ok_or(BAD_IDENTITY)?;
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .map_err(|_| PROTOCOL)?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|_| BAD_IDENTITY)?;
        config.alpn_protocols = alpn_protocols;
        // No session is kept for a client that comes again, as on Linux.
        config.session_storage = Arc::new(NoServerSessionStorage {});
        config.send_tls13_tickets = 0;
        return Ok(Config::Server(Arc::new(config)));
    }
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    if !from.roots.is_empty() {
        for root in certificates(from.roots).ok_or(BAD_ROOTS)? {
            roots.add(root).map_err(|_| BAD_ROOTS)?;
        }
    }
    let builder = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .map_err(|_| PROTOCOL)?
        .with_root_certificates(roots);
    let mut config = if from.cert.is_empty() && from.key.is_empty() {
        builder.with_no_client_auth()
    } else {
        let (chain, key) = identity().ok_or(BAD_IDENTITY)?;
        builder
            .with_client_auth_cert(chain, key)
            .map_err(|_| BAD_IDENTITY)?
    };
    config.alpn_protocols = alpn_protocols;
    config.resumption = Resumption::disabled();
    Ok(Config::Client(Arc::new(config)))
}

// --- The five functions ---

fn connection(from: &From<'_>, host: &[u8]) -> Result<Connection, i64> {
    let name = || {
        let name = host.strip_suffix(b".").unwrap_or(host).to_ascii_lowercase();
        let name = String::from_utf8(name).ok()?;
        ServerName::try_from(name).ok()
    };
    let name = if from.server {
        None
    } else {
        Some(name().ok_or(BAD_HOST)?)
    };
    match (config(from)?, name) {
        (Config::Client(config), Some(name)) => {
            ClientConnection::new(config, name).map(Connection::from)
        }
        (Config::Server(config), _) => ServerConnection::new(config).map(Connection::from),
        (Config::Client(_), None) => unreachable!("ruled out: a client has a name"),
    }
    .map_err(|_| PROTOCOL)
}

fn new_tls(socket: isize, from: &From<'_>, host: &[u8]) -> *mut c_void {
    // ruled out: a socket of these systems is a small number, and another is none, which
    // the first read says.
    let socket = libc::c_int::try_from(socket).unwrap_or(-1);
    #[cfg(target_os = "macos")]
    // SAFETY: the option is a number, and has its size.
    unsafe {
        let yes: libc::c_int = 1;
        let size = size_of_val(&yes) as libc::socklen_t;
        let at = (&raw const yes).cast();
        libc::setsockopt(socket, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, at, size);
    }
    let made = connection(from, host);
    let failed = made.as_ref().err().copied().unwrap_or(0);
    let tls = Tls {
        socket: Socket(socket),
        connection: made.ok(),
        alpn: from.alpn.to_vec(),
        ready: false,
        taken: 0,
        failed,
    };
    Box::into_raw(Box::new(tls)).cast()
}

/// # Safety
/// `at` has `len` bytes that no one changes meanwhile, or `len` is 0.
unsafe fn bytes<'a>(at: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: the caller's word.
    unsafe { std::slice::from_raw_parts(at, len) }
}

/// `hd_tls_connect` of `tls.h`.
///
/// # Safety
/// Each pointer has its length, and the socket stays open until [`hd_tls_close`].
#[must_use]
pub unsafe extern "C" fn hd_tls_connect(
    socket: isize,
    host: *const u8,
    host_len: usize,
    alpn: *const u8,
    alpn_len: usize,
    ca: *const u8,
    ca_len: usize,
    cert: *const u8,
    cert_len: usize,
    key: *const u8,
    key_len: usize,
) -> *mut c_void {
    // SAFETY: the caller's word for each.
    let (from, host) = unsafe {
        let from = From {
            server: false,
            alpn: bytes(alpn, alpn_len),
            roots: bytes(ca, ca_len),
            cert: bytes(cert, cert_len),
            key: bytes(key, key_len),
        };
        (from, bytes(host, host_len))
    };
    new_tls(socket, &from, host)
}

/// `hd_tls_accept` of `tls.h`.
///
/// # Safety
/// As [`hd_tls_connect`].
#[must_use]
pub unsafe extern "C" fn hd_tls_accept(
    socket: isize,
    cert: *const u8,
    cert_len: usize,
    key: *const u8,
    key_len: usize,
) -> *mut c_void {
    // SAFETY: the caller's word for each.
    let from = unsafe {
        From {
            server: true,
            alpn: b"\x08http/1.1",
            roots: &[],
            cert: bytes(cert, cert_len),
            key: bytes(key, key_len),
        }
    };
    new_tls(socket, &from, &[])
}

/// `hd_tls_read` of `tls.h`.
///
/// # Safety
/// `tls` is open, no other thread uses it, and `to` has `len` bytes that were written.
pub unsafe extern "C" fn hd_tls_read(tls: *mut c_void, to: *mut u8, len: usize) -> i64 {
    // SAFETY: the caller's word.
    unsafe { (*tls.cast::<Tls>()).read(std::slice::from_raw_parts_mut(to, len)) }
}

/// `hd_tls_write` of `tls.h`.
///
/// # Safety
/// `tls` is open, no other thread uses it, and `from` has `len` bytes.
pub unsafe extern "C" fn hd_tls_write(tls: *mut c_void, from: *const u8, len: usize) -> i64 {
    // SAFETY: the caller's word.
    let (tls, from) = unsafe { (&mut *tls.cast::<Tls>(), bytes(from, len)) };
    if from.is_empty() {
        tls.protocol()
    } else {
        tls.write(from)
    }
}

/// `hd_tls_close` of `tls.h`.
///
/// # Safety
/// No one uses `tls` after this.
pub unsafe extern "C" fn hd_tls_close(tls: *mut c_void) {
    if tls.is_null() {
        return;
    }
    // SAFETY: `new_tls` made it so, and the caller gives it up.
    let mut tls = unsafe { Box::from_raw(tls.cast::<Tls>()) };
    if let (Some(connection), true, 0) = (&mut tls.connection, tls.ready, tls.failed) {
        connection.send_close_notify();
        // If the socket takes that now.
        let _ = send(connection, &mut tls.socket);
    }
}
