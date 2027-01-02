//! The five calls of TLS (`src/os/tls/tls.h`) over sockets of this machine, against
//! rustls. On Windows that is another library, so a fault is not on both sides; elsewhere
//! this side is rustls too.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hd_engine::os::tls::{hd_tls_accept, hd_tls_close, hd_tls_connect, hd_tls_read, hd_tls_write};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::WebPkiClientVerifier;
use rustls::{
    ClientConfig, ClientConnection, Connection, RootCertStore, ServerConfig, ServerConnection,
};

const ROOT: &str = include_str!("tls/root.pem");
/// Signed by `ROOT`, and signs `CHAIN`, which has it after the server's own.
const MIDDLE: &str = include_str!("tls/mid.pem");
/// For `localhost`, `*.wild.test`, `127.0.0.1` and `::1`.
const CHAIN: &str = include_str!("tls/chain.pem");
/// The key of `CHAIN` and `EXPIRED`, as SEC 1 has it.
const EC_KEY: &str = include_str!("tls/ec-key.pem");
/// The same with a password, which hd has no way to give.
const ENCRYPTED_KEY: &str = include_str!("tls/encrypted-key.pem");
const RSA: &str = include_str!("tls/rsa.pem");
/// As PKCS #1 has it.
const RSA_KEY: &str = include_str!("tls/rsa-key.pem");
const EXPIRED: &str = include_str!("tls/expired.pem");
/// As PKCS #8 has it, with its certificate and the root of that.
const PKCS8_KEY: &str = include_str!("../../../host/fixtures/tls/server-key.pem");
const PKCS8_CERT: &str = include_str!("../../../host/fixtures/tls/server.pem");
const PKCS8_ROOT: &str = include_str!("../../../host/fixtures/tls/ca.pem");
/// A client's own certificate, then the one that signed it, which `CLIENTS` signed.
const CLIENT: &str = include_str!("tls/client-chain.pem");
const CLIENT_KEY: &str = include_str!("tls/client-key.pem");
const CLIENTS: &str = include_str!("tls/client-root.pem");
/// For `localhost` and `CLIENT_KEY`. `CLIENTS` signed the one that signed it, which is in
/// no file: Windows keeps each that a test shows, and finds it for the next.
const WITHOUT_MIDDLE: &str = include_str!("tls/without-middle.pem");

const HTTP: &[u8] = b"\x08http/1.1";
const BOTH: &[u8] = b"\x02h2\x08http/1.1";

const WANT_READ: i64 = -1;
const WANT_WRITE: i64 = -2;
const TRUNCATED: i64 = -3;
const BAD_ROOTS: i64 = -6;
const BAD_IDENTITY: i64 = -7;
const UNTRUSTED: i64 = -8;
const EXPIRED_CODE: i64 = -9;
const WRONG_HOST: i64 = -10;
const NO_PROTOCOL: i64 = -12;
const PROTOCOL: i64 = -13;
const SOCKET: i64 = -4096;

/// hd's side, with the socket that it uses.
struct Tls {
    at: *mut c_void,
    socket: TcpStream,
}

// SAFETY: one thread at a time uses it, which is all that `tls.h` asks.
unsafe impl Send for Tls {}

#[cfg(unix)]
fn number(socket: &TcpStream) -> isize {
    use std::os::fd::AsRawFd as _;
    socket.as_raw_fd() as isize
}

#[cfg(windows)]
fn number(socket: &TcpStream) -> isize {
    use std::os::windows::io::AsRawSocket as _;
    // ruled out: a socket is a handle, which has the size of a pointer.
    isize::try_from(socket.as_raw_socket().cast_signed()).expect("a socket")
}

impl Tls {
    fn connect(socket: TcpStream, host: &str, alpn: &[u8], ca: &str) -> Tls {
        Tls::connect_as(socket, host, alpn, ca, "", "")
    }

    /// As the client that `cert` and `key` say.
    fn connect_as(
        socket: TcpStream,
        host: &str,
        alpn: &[u8],
        ca: &str,
        cert: &str,
        key: &str,
    ) -> Tls {
        // SAFETY: each pointer has its length, and the socket lives as long as `Tls`.
        let at = unsafe {
            hd_tls_connect(
                number(&socket),
                host.as_ptr(),
                host.len(),
                alpn.as_ptr(),
                alpn.len(),
                ca.as_ptr(),
                ca.len(),
                cert.as_ptr(),
                cert.len(),
                key.as_ptr(),
                key.len(),
            )
        };
        assert!(!at.is_null());
        Tls { at, socket }
    }

    fn accept(socket: TcpStream, cert: &str, key: &str) -> Tls {
        // SAFETY: as in `connect`.
        let at = unsafe {
            hd_tls_accept(
                number(&socket),
                cert.as_ptr(),
                cert.len(),
                key.as_ptr(),
                key.len(),
            )
        };
        assert!(!at.is_null());
        Tls { at, socket }
    }

    fn read(&mut self, to: &mut [u8]) -> i64 {
        // SAFETY: `at` is live until the drop, and `to` has its length.
        unsafe { hd_tls_read(self.at, to.as_mut_ptr(), to.len()) }
    }

    fn write(&mut self, from: &[u8]) -> i64 {
        // SAFETY: as in `read`.
        unsafe { hd_tls_write(self.at, from.as_ptr(), from.len()) }
    }

    fn handshake(&mut self) -> i64 {
        self.write(&[])
    }
}

impl Drop for Tls {
    fn drop(&mut self) {
        // SAFETY: nothing uses `at` after this, and the socket is still open.
        unsafe { hd_tls_close(self.at) }
    }
}

/// rustls's side.
struct Peer {
    tls: Connection,
    socket: TcpStream,
    /// What it read.
    got: Vec<u8>,
    /// The end of the other side: with `close_notify`, or without.
    end: Option<bool>,
    failed: Option<String>,
}

impl Peer {
    fn server(socket: TcpStream, cert: &str, key: &str, alpn: &[&str]) -> Peer {
        Peer::server_of(socket, cert, key, alpn, rustls::ALL_VERSIONS)
    }

    fn server_of(
        socket: TcpStream,
        cert: &str,
        key: &str,
        alpn: &[&str],
        versions: &[&'static rustls::SupportedProtocolVersion],
    ) -> Peer {
        Peer::server_for(socket, cert, key, alpn, versions, None)
    }

    /// With `clients`, it takes only a client that leads to that root.
    fn server_for(
        socket: TcpStream,
        cert: &str,
        key: &str,
        alpn: &[&str],
        versions: &[&'static rustls::SupportedProtocolVersion],
        clients: Option<&str>,
    ) -> Peer {
        let chain = CertificateDer::pem_slice_iter(cert.as_bytes())
            .collect::<Result<_, _>>()
            .expect("a chain");
        let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).expect("a key");
        let asks = match clients {
            None => WebPkiClientVerifier::no_client_auth(),
            Some(root) => {
                WebPkiClientVerifier::builder_with_provider(Arc::new(roots(root)), provider())
                    .build()
                    .expect("a verifier")
            }
        };
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(versions)
            .expect("versions")
            .with_client_cert_verifier(asks)
            .with_single_cert(chain, key)
            .expect("an identity");
        config.alpn_protocols = alpn.iter().map(|name| name.as_bytes().to_vec()).collect();
        let tls = ServerConnection::new(Arc::new(config)).expect("a server");
        Peer::new(tls.into(), socket)
    }

    fn client(socket: TcpStream, ca: &str, alpn: &[&str]) -> Peer {
        let mut config = ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .expect("versions")
            .with_root_certificates(roots(ca))
            .with_no_client_auth();
        config.alpn_protocols = alpn.iter().map(|name| name.as_bytes().to_vec()).collect();
        let host = ServerName::try_from("localhost").expect("a name");
        let tls = ClientConnection::new(Arc::new(config), host).expect("a client");
        Peer::new(tls.into(), socket)
    }

    fn new(tls: Connection, socket: TcpStream) -> Peer {
        Peer {
            tls,
            socket,
            got: Vec::new(),
            end: None,
            failed: None,
        }
    }

    /// Steps until the other side ended or the connection failed.
    #[track_caller]
    fn finish(&mut self) {
        until(|| {
            self.step();
            (self.end.is_some() || self.failed.is_some()).then_some(())
        });
    }

    /// Does what the socket allows now.
    fn step(&mut self) {
        // After a failure, only its alert is left to send.
        while self.tls.wants_write() && self.tls.write_tls(&mut self.socket).is_ok() {}
        if self.failed.is_some() || self.end.is_some() {
            return;
        }
        match self.tls.read_tls(&mut self.socket) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => return,
            Err(error) => {
                self.failed = Some(error.to_string());
                return;
            }
        }
        if let Err(error) = self.tls.process_new_packets() {
            self.failed = Some(error.to_string());
        }
        let mut room = [0; 16384];
        loop {
            match self.tls.reader().read(&mut room) {
                Ok(0) => self.end = Some(true),
                Ok(len) => {
                    self.got.extend_from_slice(&room[..len]);
                    continue;
                }
                Err(error) if error.kind() == ErrorKind::UnexpectedEof => self.end = Some(false),
                Err(_) => {}
            }
            return;
        }
    }
}

fn roots(pem: &str) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    for root in CertificateDer::pem_slice_iter(pem.as_bytes()) {
        roots.add(root.expect("a root")).expect("a root");
    }
    roots
}

#[expect(deprecated, reason = "the provider that hd_host has")]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Two ends of a connection, neither of which blocks.
fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let one = TcpStream::connect(listener.local_addr().expect("an address")).expect("a socket");
    let (other, _) = listener.accept().expect("the other end");
    for end in [&one, &other] {
        end.set_nonblocking(true).expect("a mode");
        end.set_nodelay(true).expect("an option");
    }
    (one, other)
}

/// Calls `ask` between the steps of `peer` until it wants nothing of the socket.
#[track_caller]
fn until_done(peer: &mut Peer, mut ask: impl FnMut() -> i64) -> i64 {
    until(|| {
        peer.step();
        let got = ask();
        (got != WANT_READ && got != WANT_WRITE).then_some(got)
    })
}

#[track_caller]
fn until<T>(mut step: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(done) = step() {
            return done;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "it hangs");
        std::thread::yield_now();
    }
}

/// What a client to `host` that trusts `ca` gets of a server with `cert` and `key`.
fn verdict(host: &str, ca: &str, cert: &str, key: &str) -> i64 {
    let (ours, theirs) = pair();
    let mut peer = Peer::server(theirs, cert, key, &[]);
    let mut tls = Tls::connect(ours, host, &[], ca);
    until_done(&mut peer, || tls.handshake())
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Schannel fails the handshake of TLS 1.2 with this server (#3384); no program of Windows uses it yet"
)]
fn a_client_speaks_each_version_and_names_its_host_and_protocols() {
    for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
        for (host, named) in [
            ("localhost", true),
            ("LOCALHOST.", true),
            ("127.0.0.1", false),
        ] {
            let (ours, theirs) = pair();
            let mut peer = Peer::server_of(theirs, CHAIN, EC_KEY, &["http/1.1"], &[version]);
            let mut tls = Tls::connect(ours, host, BOTH, ROOT);
            // The second of `BOTH`, and the same when it is asked again.
            assert_eq!(until_done(&mut peer, || tls.handshake()), 2, "{host}");
            assert_eq!(tls.handshake(), 2);
            assert_eq!(tls.write(b"ping"), 4);
            until(|| {
                peer.step();
                (peer.got == b"ping").then_some(())
            });
            let Connection::Server(server) = &mut peer.tls else {
                unreachable!("it is a server");
            };
            assert_eq!(server.server_name(), named.then_some("localhost"));
            assert_eq!(server.protocol_version(), Some(version.version));
            server.writer().write_all(b"pong").expect("room");
            server.send_close_notify();
            let mut room = [0; 9];
            assert_eq!(until_done(&mut peer, || tls.read(&mut room)), 4);
            assert_eq!(&room[..4], b"pong");
            assert_eq!(until_done(&mut peer, || tls.read(&mut room)), 0);
            assert_eq!(tls.read(&mut room), 0, "the end stays");
            drop(tls);
            peer.finish();
            assert_eq!(peer.end, Some(true), "{:?}", peer.failed);
        }
    }
}

#[test]
fn a_connection_moves_more_than_the_sockets_hold() {
    // Linux alone lets the two sockets hold 10 MB.
    let sent: Vec<u8> = (0..24_000_000u32)
        .map(|k| (k.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
        let (ours, theirs) = pair();
        let mut peer = Peer::server_of(theirs, RSA, RSA_KEY, &[], &[version]);
        let mut tls = Tls::connect(ours, "localhost", HTTP, ROOT);
        // No protocol of the server's, which is no error.
        assert_eq!(until_done(&mut peer, || tls.handshake()), 0);

        let (mut at, mut waited) = (0, false);
        until(|| {
            // The bytes move between two calls, and the peer reads only when asked to
            // wait, so the sockets fill.
            let moved = sent[at..sent.len().min(at + 50_000)].to_vec();
            match tls.write(&moved) {
                WANT_WRITE => {
                    waited = true;
                    (0..8).for_each(|_| peer.step());
                }
                got => at += usize::try_from(got).expect("bytes or a wait"),
            }
            (at == sent.len()).then_some(())
        });
        assert!(waited, "the sockets took all at once");
        until(|| {
            peer.step();
            (peer.got.len() == sent.len()).then_some(())
        });
        assert!(peer.got == sent);

        let (mut back, mut given) = (Vec::new(), 0);
        let mut room = vec![0; 40_000];
        until(|| {
            if given < sent.len() && !peer.tls.wants_write() {
                let end = sent.len().min(given + 50_000);
                given += peer.tls.writer().write(&sent[given..end]).expect("room");
            }
            peer.step();
            let got = tls.read(&mut room);
            if got != WANT_READ {
                let got = usize::try_from(got).expect("bytes or a wait");
                back.extend_from_slice(&room[..got]);
            }
            (back.len() == sent.len()).then_some(())
        });
        assert!(back == sent);
    }
}

#[test]
fn a_certificate_is_checked_for_its_root_its_time_and_its_host() {
    let good = |host| verdict(host, ROOT, CHAIN, EC_KEY);
    assert_eq!(good("localhost"), 0);
    assert_eq!(good("a.wild.test"), 0);
    assert_eq!(good("::1"), 0);
    assert_eq!(verdict("localhost", PKCS8_ROOT, PKCS8_CERT, PKCS8_KEY), 0);
    // More than one root, with text between, and one that did not sign itself.
    let roots = format!("{PKCS8_ROOT}\nThe other:\n{ROOT}");
    assert_eq!(verdict("localhost", &roots, CHAIN, EC_KEY), 0);
    assert_eq!(verdict("localhost", MIDDLE, CHAIN, EC_KEY), 0);

    for host in ["a.test", "wild.test", "a.b.wild.test", "127.0.0.2", "::2"] {
        assert_eq!(good(host), WRONG_HOST, "{host}");
    }
    assert_eq!(verdict("localhost", "", CHAIN, EC_KEY), UNTRUSTED);
    assert_eq!(verdict("localhost", PKCS8_ROOT, CHAIN, EC_KEY), UNTRUSTED);
    // A chain without its middle.
    let alone = verdict("localhost", CLIENTS, WITHOUT_MIDDLE, CLIENT_KEY);
    assert_eq!(alone, UNTRUSTED);
    assert_eq!(verdict("localhost", ROOT, EXPIRED, EC_KEY), EXPIRED_CODE);
}

#[test]
fn a_failed_check_ends_the_connection_for_good() {
    let (ours, theirs) = pair();
    let mut peer = Peer::server(theirs, CHAIN, EC_KEY, &[]);
    let mut tls = Tls::connect(ours, "a.test", HTTP, ROOT);
    // A write with bytes fails as the handshake does, and sends none of them.
    assert_eq!(until_done(&mut peer, || tls.write(b"secret")), WRONG_HOST);
    assert_eq!(tls.write(b"secret"), WRONG_HOST);
    assert_eq!(tls.read(&mut [0; 9]), WRONG_HOST);
    drop(tls);
    peer.finish();
    assert!(peer.got.is_empty());
}

#[test]
fn a_server_takes_each_kind_of_key() {
    for (cert, key, root) in [
        (CHAIN, EC_KEY, ROOT),
        (RSA, RSA_KEY, ROOT),
        (PKCS8_CERT, PKCS8_KEY, PKCS8_ROOT),
    ] {
        // Once with the identity new, and once with it kept.
        for (alpn, place) in [(&["h2", "http/1.1"][..], 1), (&[], 0)] {
            let (ours, theirs) = pair();
            let mut peer = Peer::client(theirs, root, alpn);
            let mut tls = Tls::accept(ours, cert, key);
            peer.tls.writer().write_all(b"GET").expect("room");
            let mut room = [0; 99];
            assert_eq!(until_done(&mut peer, || tls.read(&mut room)), 3);
            assert_eq!(tls.handshake(), place);
            assert_eq!(
                peer.tls.alpn_protocol(),
                (place == 1).then_some(&b"http/1.1"[..])
            );
            assert_eq!(until_done(&mut peer, || tls.write(b"200")), 3);
            drop(tls);
            peer.finish();
            assert_eq!(peer.end, Some(true), "{:?}", peer.failed);
            assert_eq!(peer.got, b"200");
        }
    }
}

/// What a client with `cert` and `key` reads of a server that takes only `clients`, and
/// how many certificates that server got.
fn asked(
    version: &'static rustls::SupportedProtocolVersion,
    clients: &str,
    cert: &str,
    key: &str,
) -> (i64, usize) {
    let (ours, theirs) = pair();
    let mut peer = Peer::server_for(theirs, CHAIN, EC_KEY, &[], &[version], Some(clients));
    let mut tls = Tls::connect_as(ours, "localhost", &[], ROOT, cert, key);
    peer.tls.writer().write_all(b"hello").expect("room");
    // In TLS 1.3 a client's handshake is done before the server says what it thinks.
    let got = until_done(&mut peer, || tls.read(&mut [0; 9]));
    (got, peer.tls.peer_certificates().map_or(0, <[_]>::len))
}

#[test]
fn a_client_shows_its_certificate_to_a_server_that_asks() {
    for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
        // The chain as it was given, once new and once kept.
        for _ in 0..2 {
            assert_eq!(asked(version, CLIENTS, CLIENT, CLIENT_KEY), (5, 2));
        }
        // One that the server does not know, and none, after the same roots with one.
        assert_eq!(asked(version, ROOT, CLIENT, CLIENT_KEY).0, PROTOCOL);
        assert_eq!(asked(version, CLIENTS, "", ""), (PROTOCOL, 0));
    }
    // To a server that does not ask it makes no difference.
    let (ours, theirs) = pair();
    let mut peer = Peer::server(theirs, CHAIN, EC_KEY, &[]);
    let mut tls = Tls::connect_as(ours, "localhost", HTTP, ROOT, CLIENT, CLIENT_KEY);
    assert_eq!(until_done(&mut peer, || tls.handshake()), 0);
    assert!(peer.tls.peer_certificates().is_none());
}

#[test]
fn a_server_refuses_a_client_without_its_protocol() {
    let (ours, theirs) = pair();
    let mut peer = Peer::client(theirs, ROOT, &["h2"]);
    let mut tls = Tls::accept(ours, CHAIN, EC_KEY);
    assert_eq!(until_done(&mut peer, || tls.handshake()), NO_PROTOCOL);
    peer.finish();
    let (ours, theirs) = pair();
    let mut peer = Peer::server(theirs, CHAIN, EC_KEY, &["h2"]);
    let mut tls = Tls::connect(ours, "localhost", HTTP, ROOT);
    assert_eq!(until_done(&mut peer, || tls.handshake()), NO_PROTOCOL);
}

#[test]
fn what_is_no_certificate_or_key_is_said_before_a_byte_is_sent() {
    let (ours, mut theirs) = pair();
    let good_then_bad =
        format!("{ROOT}-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n");
    for ca in ["no PEM", EC_KEY, &good_then_bad] {
        let mut tls = Tls::connect(ours.try_clone().expect("a socket"), "localhost", HTTP, ca);
        assert_eq!(tls.handshake(), BAD_ROOTS, "{ca}");
        assert_eq!(tls.read(&mut [0]), BAD_ROOTS);
    }
    let mut unusable = Tls::accept(ours.try_clone().expect("a socket"), "", "");
    assert_eq!(unusable.handshake(), BAD_IDENTITY);
    drop(unusable);
    for (cert, key) in [
        (CHAIN, ""),
        ("", EC_KEY),
        (CHAIN, RSA_KEY),
        (RSA, EC_KEY),
        (CHAIN, CHAIN),
        (CHAIN, ENCRYPTED_KEY),
    ] {
        let mut tls = Tls::accept(ours.try_clone().expect("a socket"), cert, key);
        assert_eq!(tls.handshake(), BAD_IDENTITY, "{cert}{key}");
        let socket = ours.try_clone().expect("a socket");
        let mut tls = Tls::connect_as(socket, "localhost", HTTP, ROOT, cert, key);
        assert_eq!(tls.handshake(), BAD_IDENTITY, "{cert}{key}");
    }
    // What can be used waits for the first read or write too.
    drop(Tls::connect(ours, "localhost", HTTP, ROOT));
    // That end may take a moment to come.
    let got = until(|| match theirs.read(&mut [0; 9]) {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
        got => Some(got),
    });
    assert_eq!(got.expect("the end"), 0);
}

#[test]
fn an_end_without_notice_is_told_from_one_with_it() {
    let (ours, theirs) = pair();
    let mut peer = Peer::server(theirs, CHAIN, EC_KEY, &[]);
    let mut tls = Tls::connect(ours, "localhost", HTTP, ROOT);
    assert_eq!(until_done(&mut peer, || tls.handshake()), 0);
    peer.tls.writer().write_all(b"part").expect("room");
    // The client's last message first, and then these.
    until(|| {
        peer.step();
        (!peer.tls.is_handshaking() && !peer.tls.wants_write()).then_some(())
    });
    peer.socket.shutdown(Shutdown::Write).expect("an end");
    let mut room = [0; 99];
    let mut read = || until(|| Some(tls.read(&mut room)).filter(|got| *got != WANT_READ));
    assert_eq!(read(), 4);
    assert_eq!(read(), TRUNCATED);
    assert_eq!(read(), TRUNCATED);

    // And within the handshake.
    let (ours, theirs) = pair();
    drop(theirs);
    let mut tls = Tls::connect(ours, "localhost", HTTP, ROOT);
    let got = until(|| Some(tls.handshake()).filter(|got| *got != WANT_READ));
    assert!(got == TRUNCATED || got < SOCKET, "{got}");
}

#[test]
fn a_peer_that_speaks_no_tls_is_an_error_of_the_protocol() {
    let (ours, mut theirs) = pair();
    let mut tls = Tls::connect(ours, "localhost", HTTP, ROOT);
    assert_eq!(tls.handshake(), WANT_READ);
    theirs
        .write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n")
        .expect("room");
    let got = until(|| Some(tls.handshake()).filter(|got| *got != WANT_READ));
    assert_eq!(got, PROTOCOL);
}

#[test]
fn an_error_of_the_socket_keeps_its_number() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let socket = TcpStream::connect(listener.local_addr().expect("an address")).expect("a socket");
    socket.set_nonblocking(true).expect("a mode");
    let mut tls = Tls::connect(socket, "localhost", HTTP, ROOT);
    assert_eq!(tls.handshake(), WANT_READ);
    // To close a socket with bytes that nobody read resets the connection.
    let (theirs, _) = listener.accept().expect("the other end");
    until(|| theirs.peek(&mut [0]).is_ok().then_some(()));
    drop(theirs);
    let got = until(|| Some(tls.handshake()).filter(|got| *got != WANT_READ));
    let reset = std::io::Error::from_raw_os_error(i32::try_from(SOCKET - got).expect("a number"));
    assert_eq!(reset.kind(), ErrorKind::ConnectionReset);
    assert!(
        tls.socket.set_nonblocking(true).is_ok(),
        "the socket is the caller's"
    );
}

/// More distinct roots than are kept, in threads that all take and replace them.
#[test]
fn threads_share_what_connections_have_in_common() {
    std::thread::scope(|scope| {
        for thread in 0..4 {
            scope.spawn(move || {
                for k in 0..15 {
                    let roots = format!("{}{ROOT}", "\n".repeat((k * 7 + thread) % 12));
                    assert_eq!(verdict("localhost", &roots, CHAIN, EC_KEY), 0);
                    assert_eq!(verdict("localhost", "", CHAIN, EC_KEY), UNTRUSTED);
                }
            });
        }
    });
}
