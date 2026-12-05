//! `hd run` serves a `serve!` program on the address its `HttpServer` grant
//! and `HD_SERVER_PORT` pick (`cli.cap.scope.server.*`), on each engine: a
//! real client gets the handler's response there, SIGTERM drains the server
//! so `serve!` returns, and a port the grant does not cover is refused
//! before anything listens.
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MAIN: &str = "use std.http.{HttpServer, Request, Response, serve}

fn hello!(_request: Request) -> Response:
    Response::status(.Ok).set_text(\"hello\")

pub fn main!() -> void $ Console + HttpServer:
    match serve!(hello):
        .Ok(()) => println(\"stopped\")
        .Err(error) => println(\"${error}\")
";

/// A package that may listen on 127.0.0.1 at any port.
fn package(engine: &str) -> hd_testkit::Scratch {
    let dir = hd_testkit::Scratch::new(
        env!("CARGO_TARGET_TMPDIR"),
        &format!("http-server-{engine}"),
    );
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"serve\"\n\n[capabilities]\nConsole = true\nHttpServer = [\"127.0.0.1\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/main.hd"), MAIN).unwrap();
    dir
}

fn run(dir: &hd_testkit::Scratch, engine: &str, port: u16, args: &[&str]) -> Command {
    let mut command = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    command
        .current_dir(dir)
        .env("HD_CACHE", crate::shared_objects(dir.cache()))
        .env("HD_SERVER_PORT", port.to_string())
        .env_remove("HD_ENGINE")
        .args(["run", "--engine", engine])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// A port no socket holds now; the server binds it next.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The whole response to one GET, once the server listens.
fn get(port: u16, child: &mut Child) -> String {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut stream = loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)) {
            break stream;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "hd ended before it listened"
        );
        assert!(Instant::now() < deadline, "nothing listened on {port}");
        std::thread::sleep(Duration::from_millis(50));
    };
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

/// A response's body, whole or chunked: each host frames it its own way.
fn body(reply: &str) -> String {
    let (head, rest) = reply.split_once("\r\n\r\n").expect("a response head");
    if !head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        return rest.to_owned();
    }
    let mut body = String::new();
    let mut rest = rest;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size, 16).expect("a chunk size");
        if size == 0 {
            break;
        }
        body.push_str(&after[..size]);
        rest = &after[size + 2..];
    }
    body
}

fn output(mut child: Child) -> (Option<i32>, String, String) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn serves_on_the_granted_port(engine: &str) {
    let dir = package(engine);
    let port = free_port();
    let mut child = run(&dir, engine, port, &[])
        .process_group(0)
        .spawn()
        .unwrap();
    let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| get(port, &mut child)));
    let pid = Pid::from_raw(i32::try_from(child.id()).unwrap());
    let _ = kill(pid, Signal::SIGTERM);
    let (status, stdout, stderr) = output(child);
    let reply = reply.unwrap_or_else(|error| std::panic::resume_unwind(error));
    assert!(
        reply.starts_with("HTTP/1.1 200 OK\r\n"),
        "{engine}: {reply}"
    );
    assert_eq!(body(&reply), "hello", "{engine}: {reply}");
    // SIGTERM is a graceful stop: serve! returns and main ends normally.
    assert_eq!(
        (status, stdout.as_str()),
        (Some(0), "stopped\n"),
        "{engine}: {stderr}"
    );

    // The flag's one entry covers port 1 alone, so HD_SERVER_PORT names a
    // port outside the grant: start! refuses it, and nothing listens.
    let child = run(&dir, engine, port, &["--cap", "HttpServer=127.0.0.1:1"])
        .spawn()
        .unwrap();
    let (status, stdout, stderr) = output(child);
    assert_eq!(
        (status, stdout),
        (
            Some(0),
            format!("listening on 127.0.0.1:{port} is not granted\n")
        ),
        "{engine}: {stderr}"
    );
}

#[test]
fn node_serves_on_the_granted_port_and_refuses_another() {
    serves_on_the_granted_port("node");
}

#[cfg(feature = "wasmtime")]
#[test]
fn wasmtime_serves_on_the_granted_port_and_refuses_another() {
    serves_on_the_granted_port("wasmtime");
}
