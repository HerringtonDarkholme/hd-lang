use std::error::Error as StdError;
use std::future::{Future, poll_fn};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::ops::Deref;
use std::pin::pin;
use std::sync::mpsc;
use std::time::Duration;

use hd_run_wasmtime::internals::runtime::io::handle;
use hd_run_wasmtime::internals::server::{
    CancelReason, Limits, RequestEnd, Server, WireIncoming, WireResponse,
};

type TestResult<Value = ()> = Result<Value, Box<dyn StdError>>;
fn limits() -> Limits {
    Limits {
        concurrency: 2,
        deadline: Duration::from_secs(20),
        cleanup: Duration::from_secs(10),
        after: Duration::from_secs(30),
        drain: Duration::from_secs(10),
        body: 1024,
        headers: 65536,
    }
}
fn run<Work: Future>(work: Work) -> TestResult<Work::Output> {
    let runtime = handle().map_err(std::io::Error::other)?;
    Ok(runtime.block_on(async { tokio::time::timeout(Duration::from_secs(5), work).await })?)
}
struct Running(Server);
impl Deref for Running {
    type Target = Server;
    fn deref(&self) -> &Server {
        &self.0
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.0.close();
    }
}
fn server(limits: Limits) -> TestResult<Running> {
    let address = "127.0.0.1:0".parse()?;
    Ok(Running(run(async { Server::start(address, limits) })??))
}
fn head(body: &str) -> WireResponse {
    WireResponse {
        status: 200,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    }
}
fn client(server: &Server) -> TestResult<BufReader<TcpStream>> {
    let socket = TcpStream::connect(server.address())?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    Ok(BufReader::new(socket))
}
type Accepted = tokio::task::JoinHandle<
    Result<Option<WireIncoming>, hd_run_wasmtime::internals::server::Error>,
>;
fn accepting(server: &Server) -> TestResult<Accepted> {
    let (send, receive) = mpsc::channel();
    let mut send = Some(send);
    let server = server.clone();
    let task = handle().map_err(std::io::Error::other)?.spawn(async move {
        let mut work = pin!(server.accept());
        poll_fn(|context| {
            let result = work.as_mut().poll(context);
            if let Some(send) = send.take() {
                let _ = send.send(());
            }
            result
        })
        .await
    });
    receive.recv_timeout(Duration::from_secs(3))?;
    Ok(task)
}
fn admitted(task: Accepted) -> TestResult<WireIncoming> {
    run(task)???.ok_or_else(|| std::io::Error::other("server stopped before admission").into())
}
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}
fn reply(client: &mut BufReader<TcpStream>, no_body: bool) -> TestResult<Reply> {
    let mut line = String::new();
    client.read_line(&mut line)?;
    let status = line
        .split_whitespace()
        .nth(1)
        .ok_or("missing status")?
        .parse()?;
    let mut headers = Vec::new();
    loop {
        line.clear();
        client.read_line(&mut line)?;
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').ok_or("missing header colon")?;
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    let mut body = Vec::new();
    if !no_body {
        if headers
            .iter()
            .any(|(name, value)| name == "transfer-encoding" && value == "chunked")
        {
            loop {
                line.clear();
                client.read_line(&mut line)?;
                let size = usize::from_str_radix(line.trim(), 16)?;
                if size == 0 {
                    line.clear();
                    client.read_line(&mut line)?;
                    break;
                }
                let start = body.len();
                body.resize(start + size, 0);
                client.read_exact(&mut body[start..])?;
                let mut crlf = [0; 2];
                client.read_exact(&mut crlf)?;
                assert_eq!(&crlf, b"\r\n");
            }
        } else if let Some((_, size)) = headers.iter().find(|(name, _)| name == "content-length") {
            body.resize(size.parse()?, 0);
            client.read_exact(&mut body)?;
        }
    }
    Ok(Reply {
        status,
        headers,
        body,
    })
}
fn get(client: &mut BufReader<TcpStream>, path: &str) -> TestResult {
    write!(
        client.get_mut(),
        "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"
    )?;
    Ok(())
}

#[test]
fn hello_keeps_connection_alive_and_retains_repeated_headers() -> TestResult {
    let server = server(limits())?;
    let mut client = client(&server)?;
    for sequence in 1..=2 {
        let accepted = accepting(&server)?;
        get(&mut client, "/hello?q=1")?;
        let job = admitted(accepted)?;
        assert_eq!(job.id.sequence, sequence);
        assert_eq!(job.request.method, "GET");
        assert_eq!(job.request.url, "http://localhost/hello?q=1");
        assert_eq!(job.client_address, "127.0.0.1");
        assert!(!job.more);
        let mut head = head("hello");
        head.headers = vec![
            ("Set-Cookie".into(), "one=1".into()),
            ("Set-Cookie".into(), "two=2".into()),
            ("Content-Length".into(), "999".into()),
            ("Date".into(), "fake".into()),
            ("Connection".into(), "X-Private".into()),
            ("X-Private".into(), "hidden".into()),
        ];
        run(server.respond(job.id, head, false))??;
        let response = reply(&mut client, false)?;
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
        assert_eq!(
            response
                .headers
                .iter()
                .filter(|(name, _)| name == "set-cookie")
                .count(),
            2
        );
        assert!(
            !response
                .headers
                .iter()
                .any(|(name, value)| name == "x-private" || value == "fake" || value == "999")
        );
        assert_eq!(server.active(), 1);
        server.finish(job.id, RequestEnd::Completed);
        assert_eq!(server.active(), 0);
    }
    Ok(())
}

// std-http.wire-server.whole-length: a whole body is framed by its length.
// An HTTP/1.0 keep-alive client (`ab -k`) needs it to reuse the
// connection, and HTTP/1.1 needs no chunks.
#[test]
fn whole_bodies_carry_their_length_and_keep_http10_connections_alive() -> TestResult {
    let server = server(limits())?;
    let mut client = client(&server)?;
    for version in ["1.0", "1.0", "1.1"] {
        let accepted = accepting(&server)?;
        let connection = if version == "1.0" {
            "Connection: keep-alive\r\n"
        } else {
            ""
        };
        write!(
            client.get_mut(),
            "GET / HTTP/{version}\r\nHost: localhost\r\n{connection}\r\n"
        )?;
        let job = admitted(accepted)?;
        run(server.respond(job.id, head("hello"), false))??;
        let response = reply(&mut client, false)?;
        server.finish(job.id, RequestEnd::Completed);
        assert_eq!(response.body, b"hello", "HTTP/{version}");
        let header = |wanted: &str| {
            response
                .headers
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(header("content-length"), Some("5"), "HTTP/{version}");
        assert_eq!(header("transfer-encoding"), None, "HTTP/{version}");
        assert_ne!(header("connection"), Some("close"), "HTTP/{version}");
    }
    Ok(())
}

#[test]
fn admission_rejects_overflow_until_lease_finish() -> TestResult {
    let mut bound = limits();
    bound.concurrency = 1;
    let server = server(bound)?;
    let mut first = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut first, "/")?;
    let job = admitted(accepted)?;
    run(server.respond(job.id, head("first"), false))??;
    assert_eq!(reply(&mut first, false)?.status, 200);
    let mut extra = client(&server)?;
    get(&mut extra, "/")?;
    let response = reply(&mut extra, false)?;
    assert_eq!(response.status, 503);
    assert!(
        response
            .headers
            .contains(&("retry-after".into(), "1".into()))
    );
    let mut upload = client(&server)?;
    upload
        .get_mut()
        .write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1000000\r\n\r\nx")?;
    assert_eq!(reply(&mut upload, false)?.status, 503);
    let mut trailing = Vec::new();
    upload.read_to_end(&mut trailing)?;
    assert!(trailing.is_empty());
    server.finish(job.id, RequestEnd::Completed);
    let accepted = accepting(&server)?;
    get(&mut extra, "/after")?;
    let next = admitted(accepted)?;
    run(server.respond(next.id, head("next"), false))??;
    server.finish(next.id, RequestEnd::Completed);
    assert_eq!(reply(&mut extra, false)?.body, b"next");
    Ok(())
}

#[test]
fn chunked_upload_streams_beyond_bounded_first_chunk() -> TestResult {
    let mut bound = limits();
    bound.body = 3;
    let server = server(bound)?;
    let mut client = client(&server)?;
    let accepted = accepting(&server)?;
    client.get_mut().write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n6\r\nabcdef\r\n3\r\nghi\r\n0\r\n\r\n")?;
    let job = admitted(accepted)?;
    assert_eq!(job.request.body, b"abc");
    assert!(job.more);
    let mut rest = Vec::new();
    loop {
        let bytes = run(server.read(job.id, 2))??;
        if bytes.is_empty() {
            break;
        }
        rest.extend(bytes);
    }
    assert_eq!(rest, b"defghi");
    run(server.respond(job.id, head("read"), false))??;
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(reply(&mut client, false)?.body, b"read");
    Ok(())
}

#[test]
fn streamed_response_ends_only_when_lease_finishes() -> TestResult {
    let server = server(limits())?;
    let mut client = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut client, "/")?;
    let job = admitted(accepted)?;
    run(server.respond(job.id, head("one"), true))??;
    run(server.write(job.id, b"two".to_vec()))??;
    run(server.write(job.id, b"three".to_vec()))??;
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(reply(&mut client, false)?.body, b"onetwothree");
    Ok(())
}

#[test]
fn header_size_is_exact_and_rejects_before_admission() -> TestResult {
    let mut bound = limits();
    bound.headers = 128;
    let server = server(bound)?;
    let mut client = client(&server)?;
    write!(
        client.get_mut(),
        "GET / HTTP/1.1\r\nHost: localhost\r\nX-Large: {}\r\n\r\n",
        "a".repeat(200)
    )?;
    assert_eq!(reply(&mut client, false)?.status, 431);
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn rejected_upload_can_continue_after_response() -> TestResult {
    let mut bound = limits();
    bound.headers = 128;
    bound.body = 65536;
    let server = server(bound)?;
    let mut client = client(&server)?;
    let request = format!(
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 32768\r\nX-Large: {}\r\n\r\n",
        "a".repeat(200)
    );
    let socket = client.get_mut();
    socket.write_all(request.as_bytes())?;
    socket.write_all(&[1; 16384])?;
    // Wait until the response is on the wire, then finish the upload
    // before consuming the status line.
    assert_eq!(socket.peek(&mut [0])?, 1);
    socket.write_all(&[2; 16384])?;
    socket.shutdown(std::net::Shutdown::Write)?;
    let mut status = String::new();
    client.read_line(&mut status)?;
    assert_eq!(status, "HTTP/1.1 431 Request Header Fields Too Large\r\n");
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn deadline_cancels_and_answers_504() -> TestResult {
    let mut bound = limits();
    bound.deadline = Duration::from_millis(100);
    let server = server(bound)?;
    let mut client = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut client, "/")?;
    let job = admitted(accepted)?;
    assert_eq!(run(server.cancelled(job.id))?, CancelReason::Deadline);
    let response = reply(&mut client, false)?;
    assert_eq!(response.status, 504);
    assert_eq!(response.body, b"request timed out");
    assert!(
        response
            .headers
            .contains(&("content-type".into(), "text/plain; charset=utf-8".into()))
    );
    assert!(run(server.respond(job.id, head("late"), false))?.is_err());
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn disconnect_cancels_its_lease_and_allows_the_next_request() -> TestResult {
    let server = server(limits())?;
    let mut first = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut first, "/")?;
    let job = admitted(accepted)?;
    drop(first);
    assert_eq!(run(server.cancelled(job.id))?, CancelReason::Disconnected);
    server.finish(job.id, RequestEnd::Completed);
    let mut next = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut next, "/")?;
    let job = admitted(accepted)?;
    run(server.respond(job.id, head("alive"), false))??;
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(reply(&mut next, false)?.body, b"alive");
    Ok(())
}

/// Waits until the server has admitted `count` requests.
fn wait_active(server: &Server, count: usize) -> TestResult {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while server.active() < count {
        if std::time::Instant::now() >= deadline {
            return Err(format!("{} of {count} requests admitted", server.active()).into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

// std-http.limits.admission: a free slot admits a request that arrives before
// any accept, and the next accepts take parked requests oldest first.
#[test]
fn a_free_slot_admits_before_any_accept_and_parks_in_order() -> TestResult {
    let server = server(limits())?;
    let mut first = client(&server)?;
    get(&mut first, "/first")?;
    wait_active(&server, 1)?;
    let mut second = client(&server)?;
    get(&mut second, "/second")?;
    wait_active(&server, 2)?;
    let mut extra = client(&server)?;
    get(&mut extra, "/extra")?;
    assert_eq!(reply(&mut extra, false)?.status, 503);
    for (expected, client) in [("/first", &mut first), ("/second", &mut second)] {
        let job = admitted(accepting(&server)?)?;
        assert!(job.request.url.ends_with(expected), "{}", job.request.url);
        run(server.respond(job.id, head(expected), false))??;
        server.finish(job.id, RequestEnd::Completed);
        assert_eq!(reply(client, false)?.body, expected.as_bytes());
    }
    assert_eq!(server.active(), 0);
    Ok(())
}

// std-http.limits.stopping-answer: a parked request no handler took gets 503
// on stop, and its slot is released.
#[test]
fn stop_answers_parked_requests_with_503() -> TestResult {
    let server = server(limits())?;
    let mut parked = client(&server)?;
    get(&mut parked, "/")?;
    wait_active(&server, 1)?;
    server.stop();
    assert_eq!(reply(&mut parked, false)?.status, 503);
    assert_eq!(server.active(), 0);
    assert!(run(server.accept())??.is_none());
    Ok(())
}

#[test]
fn graceful_stop_drains_and_timeout_cancels() -> TestResult {
    let mut bound = limits();
    bound.drain = Duration::from_millis(100);
    let server = server(bound)?;
    let mut first = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut first, "/")?;
    let job = admitted(accepted)?;
    let waiting = accepting(&server)?;
    server.stop();
    assert!(run(waiting)???.is_none());
    assert_eq!(run(server.cancelled(job.id))?, CancelReason::Stopping);
    assert_eq!(reply(&mut first, false)?.status, 503);
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn client_that_never_reads_hits_the_write_deadline() -> TestResult {
    let mut bound = limits();
    let deadline = Duration::from_millis(200);
    bound.deadline = deadline;
    let server = server(bound)?;
    let mut client = client(&server)?;
    socket2::SockRef::from(client.get_ref()).set_recv_buffer_size(1024)?;
    let accepted = accepting(&server)?;
    get(&mut client, "/")?;
    let job = admitted(accepted)?;
    run(server.respond(job.id, head(""), true))??;
    // A write may fit in the platform's socket buffers even when the
    // application never reads. Exercise that successful path first, then
    // stream bounded chunks until real backpressure hits the write deadline.
    run(server.write(job.id, vec![97]))??;
    let (error, elapsed) = run(async {
        let mut accepted = std::time::Instant::now();
        loop {
            if let Err(error) = server.write(job.id, vec![97; 65536]).await {
                break (error, accepted.elapsed());
            }
            accepted = std::time::Instant::now();
        }
    })?;
    assert!(
        elapsed <= deadline * 3,
        "write waited {elapsed:?} after its last accepted chunk"
    );
    assert!(matches!(
        error,
        hd_run_wasmtime::internals::server::Error::Expired
    ));
    assert_eq!(run(server.cancelled(job.id))?, CancelReason::Deadline);
    server.finish(job.id, RequestEnd::Abandoned);
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn bodyless_responses_suppress_whole_and_streamed_bytes() -> TestResult {
    let server = server(limits())?;
    for (method, status) in [("HEAD", 200), ("GET", 204), ("GET", 205), ("GET", 304)] {
        let mut client = client(&server)?;
        let accepted = accepting(&server)?;
        write!(
            client.get_mut(),
            "{method} / HTTP/1.1\r\nHost: localhost\r\n\r\n"
        )?;
        let job = admitted(accepted)?;
        let mut response = head("hidden");
        response.status = status;
        run(server.respond(job.id, response, true))??;
        run(server.write(job.id, b"also hidden".to_vec()))??;
        server.finish(job.id, RequestEnd::Completed);
        assert_eq!(reply(&mut client, true)?.status, status);
    }
    Ok(())
}

#[test]
fn wrong_generation_and_duplicate_finish_cannot_release_another_lease() -> TestResult {
    let server = server(limits())?;
    let mut client = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut client, "/")?;
    let job = admitted(accepted)?;
    let mut stale = job.id;
    stale.generation += 1;
    server.finish(stale, RequestEnd::Abandoned);
    assert_eq!(server.active(), 1);
    assert!(run(server.read(stale, 1))?.is_err());
    run(server.respond(job.id, head("live"), false))??;
    server.finish(job.id, RequestEnd::Completed);
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(reply(&mut client, false)?.body, b"live");
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn framing_conflict_uses_transfer_encoding_and_closes_in_both_header_orders() -> TestResult {
    for headers in [
        "Content-Length: 99\r\nTransfer-Encoding: chunked\r\n",
        "Transfer-Encoding: chunked\r\nContent-Length: 99\r\n",
    ] {
        let server = server(limits())?;
        let waiting = accepting(&server)?;
        let mut client = client(&server)?;
        write!(
            client.get_mut(),
            "POST / HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n5\r\nhello\r\n0\r\n\r\n"
        )?;
        let incoming = admitted(waiting)?;
        assert_eq!(incoming.request.body, b"hello");
        assert!(
            !incoming
                .request
                .headers
                .iter()
                .any(|(name, _)| name == "content-length")
        );
        run(server.respond(incoming.id, head("accepted"), false))??;
        server.finish(incoming.id, RequestEnd::Completed);
        let response = reply(&mut client, false)?;
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"accepted");
        let mut trailing = Vec::new();
        client.read_to_end(&mut trailing)?;
        assert!(trailing.is_empty());
        assert_eq!(server.active(), 0);
    }
    Ok(())
}

#[test]
fn aborted_accept_is_removed_before_the_next_arrival() -> TestResult {
    let server = server(limits())?;
    let accepted = accepting(&server)?;
    accepted.abort();
    assert!(run(accepted)?.is_err());
    let next = accepting(&server)?;
    let mut client = client(&server)?;
    get(&mut client, "/")?;
    let job = admitted(next)?;
    run(server.respond(job.id, head("next"), false))??;
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(reply(&mut client, false)?.body, b"next");
    Ok(())
}

#[test]
fn post_response_work_observes_after_then_cleanup_bounds() -> TestResult {
    let mut bound = limits();
    bound.after = Duration::from_millis(20);
    bound.cleanup = Duration::from_millis(20);
    let server = server(bound)?;
    let mut client = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut client, "/")?;
    let job = admitted(accepted)?;
    run(server.respond(job.id, head("sent"), false))??;
    assert_eq!(reply(&mut client, false)?.body, b"sent");
    assert_eq!(run(server.cancelled(job.id))?, CancelReason::Stopping);
    run(async {
        while server.active() != 0 {
            tokio::task::yield_now().await;
        }
    })?;
    assert!(run(server.read(job.id, 1))?.is_err());
    Ok(())
}

#[test]
fn zero_workers_still_admits_one_retained_loop_like_the_sdk() -> TestResult {
    let mut bound = limits();
    bound.concurrency = 0;
    let server = server(bound)?;
    let mut client = client(&server)?;
    let accepted = accepting(&server)?;
    get(&mut client, "/")?;
    let job = admitted(accepted)?;
    run(server.respond(job.id, head("one worker"), false))??;
    server.finish(job.id, RequestEnd::Completed);
    assert_eq!(reply(&mut client, false)?.body, b"one worker");
    Ok(())
}

#[test]
fn initial_upload_deadline_keeps_the_same_accept_for_the_next_request() -> TestResult {
    let mut bound = limits();
    bound.deadline = Duration::from_millis(100);
    let server = server(bound)?;
    let waiting = accepting(&server)?;
    let mut bad = client(&server)?;
    bad.get_mut()
        .write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1000\r\n\r\nx")?;
    assert_eq!(reply(&mut bad, false)?.status, 504);
    assert_eq!(server.active(), 0);
    let mut next = client(&server)?;
    get(&mut next, "/next")?;
    let accepted = admitted(waiting)?;
    run(server.respond(accepted.id, head("still serving"), false))??;
    server.finish(accepted.id, RequestEnd::Completed);
    assert_eq!(reply(&mut next, false)?.body, b"still serving");
    Ok(())
}

#[test]
fn ignored_incomplete_upload_closes_after_delivering_the_full_response() -> TestResult {
    let mut bound = limits();
    bound.body = 1;
    let server = server(bound)?;
    let waiting = accepting(&server)?;
    let mut client = client(&server)?;
    client
        .get_mut()
        .write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1000000\r\n\r\nx")?;
    let accepted = admitted(waiting)?;
    run(server.respond(accepted.id, head("complete response"), false))??;
    server.finish(accepted.id, RequestEnd::Completed);
    assert_eq!(reply(&mut client, false)?.body, b"complete response");
    let mut trailing = Vec::new();
    client.read_to_end(&mut trailing)?;
    assert!(trailing.is_empty());
    assert_eq!(server.active(), 0);
    Ok(())
}

#[test]
fn registered_clock_handle_uses_scalar_arguments_and_preserves_wait_finish() -> TestResult {
    use hd_base::HashSet;
    use hd_run_wasmtime::internals::abi::{Instant, Timestamp};
    use hd_run_wasmtime::internals::codec::{Dec, Wire};
    use hd_run_wasmtime::internals::host::{Host, define};
    use hd_run_wasmtime::internals::wasmtime_config;
    use hd_run_wasmtime::{EngineConfig, RuntimeProfile};
    use wasm_encoder::{
        EntityType, ExportKind, ExportSection, ImportSection, MemorySection, MemoryType, Module,
        TypeSection, ValType,
    };

    let methods = [
        ("clock", vec![ValType::I32], vec![ValType::I32]),
        ("Clock.now", vec![ValType::I32], vec![ValType::I32]),
        ("Clock.monotonic", vec![ValType::I32], vec![ValType::I32]),
        (
            "Clock.sleep.start",
            vec![ValType::I32, ValType::I64],
            vec![ValType::I32, ValType::I32],
        ),
        ("Clock.sleep.finish", vec![ValType::I32], vec![ValType::I32]),
    ];
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut exports = ExportSection::new();
    for (index, (name, params, results)) in methods.into_iter().enumerate() {
        let index = u32::try_from(index)?;
        types.ty().function(params, results);
        imports.import("hd:HttpServer", name, EntityType::Function(index));
        exports.export(name, ExportKind::Func, index);
    }
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum: Some(1),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    exports.export("hd.x", ExportKind::Memory, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&memories)
        .section(&exports);
    let engine = wasmtime::Engine::new(&wasmtime_config(EngineConfig::default()))?;
    let module = wasmtime::Module::new(&engine, module.finish())?;
    let mut linker = wasmtime::Linker::new(&engine);
    define(
        &mut linker,
        &module,
        RuntimeProfile::Default,
        &mut HashSet::default(),
    )?;
    let mut store = wasmtime::Store::new(&engine, Host::placeholder());
    store.set_epoch_deadline(1);
    let instance = linker.instantiate(&mut store, &module)?;
    let memory = instance
        .get_memory(&mut store, "hd.x")
        .ok_or("no exchange memory")?;
    store.data_mut().memory = Some(memory);
    memory.write(&mut store, 0, &[0, 0])?;
    let clock = instance.get_typed_func::<i32, i32>(&mut store, "clock")?;
    assert!(
        clock.call(&mut store, 0).is_err(),
        "the request ID must decode even for an ordinary default handle"
    );
    assert_eq!(clock.call(&mut store, 2)?, 1);
    assert_eq!(memory.data(&store)[0], 1);
    let now = instance.get_typed_func::<i32, i32>(&mut store, "Clock.now")?;
    let size = usize::try_from(now.call(&mut store, 1)?)?;
    let point = Timestamp::dec(&mut Dec::new(&memory.data(&store)[..size]))?;
    assert!(point.seconds > 0);
    assert!(point.nanos < 1_000_000_000);
    assert!(now.call(&mut store, 2).is_err());
    let monotonic = instance.get_typed_func::<i32, i32>(&mut store, "Clock.monotonic")?;
    let size = usize::try_from(monotonic.call(&mut store, 1)?)?;
    let before = Instant::dec(&mut Dec::new(&memory.data(&store)[..size]))?;
    let sleep =
        instance.get_typed_func::<(i32, i64), (i32, i32)>(&mut store, "Clock.sleep.start")?;
    let (pending, operation) = sleep.call(&mut store, (1, 1_000_000))?;
    assert_eq!(pending, 1);
    let limit = std::time::Instant::now() + Duration::from_secs(2);
    while !store.data_mut().reactor.due().contains(&operation) {
        if std::time::Instant::now() >= limit {
            return Err("clock did not complete".into());
        }
        store.data().reactor.wait_until(Some(limit), None);
    }
    let finish = instance.get_typed_func::<i32, i32>(&mut store, "Clock.sleep.finish")?;
    assert_eq!(finish.call(&mut store, operation)?, 0);
    assert!(!store.data().reactor.waiting());
    let size = usize::try_from(monotonic.call(&mut store, 1)?)?;
    let after = Instant::dec(&mut Dec::new(&memory.data(&store)[..size]))?;
    assert!(after.nanos < 1_000_000_000);
    assert!((after.seconds, after.nanos) >= (before.seconds, before.nanos));
    Ok(())
}
