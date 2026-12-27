use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

pub(crate) fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    // A socket accepted from a nonblocking listener can inherit that
    // mode. Explicitly normalize fixture sockets so read timeouts bound
    // blocking reads instead of racing the arrival of request bytes.
    stream.set_nonblocking(false).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let remaining = until.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "request completes within fixture budget"
        );
        stream.set_read_timeout(Some(remaining)).unwrap();
        let n = loop {
            match stream.read(&mut buf) {
                Ok(n) => break n,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => panic!("request completes within fixture budget: {error}"),
            }
        };
        assert_ne!(n, 0);
        bytes.extend_from_slice(&buf[..n]);
        if let Some(end) = header_end(&bytes) {
            let header = String::from_utf8_lossy(&bytes[..end]);
            let length = header
                .lines()
                .filter_map(|s| s.split_once(':'))
                .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
                .map_or(0, |(_, v)| v.trim().parse::<usize>().unwrap());
            let chunked = header
                .to_ascii_lowercase()
                .contains("transfer-encoding: chunked");
            if bytes.len() >= end + length && (!chunked || bytes.ends_with(b"0\r\n\r\n")) {
                return bytes;
            }
        }
    }
}

fn header_end(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|at| at + 4)
}

pub(crate) fn write_response(stream: &mut TcpStream, mut bytes: &[u8]) -> std::io::Result<()> {
    // Bound the whole response, not each partial write independently.
    let until = Instant::now() + Duration::from_secs(2);
    while !bytes.is_empty() {
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "response exceeds fixture budget",
            ));
        }
        stream.set_write_timeout(Some(remaining))?;
        match stream.write(bytes) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "fixture response socket closed",
                ));
            }
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn server(response: Vec<u8>) -> (String, std::thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/path?q=1", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let mut stream = bounded_accept(&listener);
        let request = read_request(&mut stream);
        write_response(&mut stream, &response).unwrap();
        request
    });
    (url, thread)
}

pub(crate) fn non_listening_socket() -> Socket {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
    socket
        .bind(
            &"127.0.0.1:0"
                .parse::<std::net::SocketAddr>()
                .unwrap()
                .into(),
        )
        .unwrap();
    // Keep the port reserved without accepting connections. Darwin
    // times these out; other platforms may refuse immediately.
    socket
}

pub(crate) fn bounded_accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < until, "request reaches loopback fixture");
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("accept: {error}"),
        }
    }
}
