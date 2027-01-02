//! A run with a journal has its sockets in the program that serves its calls
//! (`src/served.rs`). That program closes them once the run ends, also while who
//! started the run still holds it. No `hd` command does that.

use std::io::Read;
use std::net::TcpListener;
use std::time::Duration;

use hd_host::internals::Shared;
use hd_host::{EngineConfig, HostIo, NativeEngine};
use hd_run::{Grants, HostSetup, Instance as _, Limits};

use super::journaled::Run;

#[test]
fn ended_instance_stops_socket_owner_while_embedding_retains_instance() {
    retained_instance_stops_socket_owner("pass", 0);
}

#[test]
fn trapped_instance_stops_socket_owner_while_embedding_retains_instance() {
    retained_instance_stops_socket_owner("panic(\"it stops\")", 3);
}

/// A program that opens three sockets, which nothing drops as they hold
/// themselves, and then ends as `end` says.
fn program(port: u16, end: &str) -> Vec<u8> {
    let source = format!(
        r#"use std.net.{{Net, TcpListener, TcpStream, UdpSocket, bind_udp, connect, listen}}

struct Held:
    listener: *mut dyn TcpListener
    socket: *mut dyn UdpSocket
    stream: *mut dyn TcpStream
    itself: (*mut Held)?

pub fn main!() -> void $ Console + Net:
    held := box(Held {{
        listener: listen!("127.0.0.1", 0).unwrap(),
        socket: bind_udp!("127.0.0.1", 0).unwrap(),
        stream: connect!("127.0.0.1", {port}).unwrap(),
        itself: .None,
    }})
    held.itself = .Some(held)
    println("open")
    {end}
"#
    );
    hd_testkit::builds::program_wasm(&source, "checked native").expect("a program")
}

fn retained_instance_stops_socket_owner(end: &str, status: u8) {
    #[cfg(unix)]
    crate::serving::offer();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // Generous, as a loaded machine is slow to end the program.
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.read(&mut [0]).unwrap()
    });
    let engine = NativeEngine::new(EngineConfig::default()).unwrap();
    let module = engine.load(&program(port, end)).unwrap();
    let setup = HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: vec![],
        program: String::new(),
    };
    let output = Shared::default();
    let io = HostIo {
        out: Box::new(output.clone()),
        err: Box::new(std::io::sink()),
        input: None,
        process: false,
    };
    let mut instance = engine.instantiate_with(&module, &setup, io).unwrap();
    let run = Run::fresh(usize::MAX, false);
    instance.wrap(std::sync::Arc::clone(&run.engine));
    let started = instance.init().status();
    assert!([0, status].contains(&started), "{started}");
    assert_eq!(hd_run::drive(&mut instance, 1000).status(), status);
    assert_eq!(output.take(), b"open\n");
    // While the ended instance is still here.
    assert_eq!(peer.join().unwrap(), 0, "the peer's stream ends");
    drop(instance);
}
