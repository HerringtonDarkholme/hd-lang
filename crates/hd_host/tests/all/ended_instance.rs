//! An instance that ended closes its sockets, also while the program that
//! embeds the engine still holds it. No `hd` command does that.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hd_host::{EngineConfig, HostIo, NativeEngine};
use hd_run::{Grants, HostSetup, Instance, Limits};
use wasm_encoder::Instruction as I;

use crate::support::*;

fn open(p: &mut Program, method: &str, host: &str, port: u16, result: Vec<u8>) {
    p.abi_call(
        "hd:Net",
        method,
        &[i32::from(port)],
        Some(&Enc::default().str(host).0),
        true,
        result,
    );
}

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);
impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn ended_instance_stops_socket_owner_while_embedding_retains_instance() {
    retained_instance_stops_socket_owner(false);
}

#[test]
fn trapped_instance_stops_socket_owner_while_embedding_retains_instance() {
    retained_instance_stops_socket_owner(true);
}

fn retained_instance_stops_socket_owner(trap: bool) {
    let (closed, peer_closed) = std::sync::mpsc::channel();
    let peer = TcpFixture::new(move |mut peer| {
        assert_eq!(
            peer.read(&mut [0]).unwrap(),
            0,
            "ending the guest stops its socket owner and closes the peer stream"
        );
        closed.send(()).unwrap();
    });
    let mut p = Program::new();
    open(&mut p, "listen", "127.0.0.1", 0, vec![0, 1]);
    open(&mut p, "bind_udp", "127.0.0.1", 0, vec![0, 2]);
    open(
        &mut p,
        "connect",
        "127.0.0.1",
        peer.address.port(),
        vec![0, 3],
    );
    if trap {
        p.instructions(&[I::Unreachable]);
    }
    // No explicit handle close: ending the instance stops the worker that
    // exclusively owns all three socket kinds. Observe stream EOF while
    // retaining the instance, without racing another test to rebind its ports.
    // Unit tests separately prove this owner's request receiver is dropped
    // after State::serve clears every handle. hd:rt.stderr has already emitted
    // the proof of all successful opens,
    // so a subsequent raw trap does not append another panic diagnostic.
    let (wasm, expected) = p.finish(7);
    let setup = HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: vec![],
        program: String::new(),
    };
    let engine = NativeEngine::new(EngineConfig::default()).unwrap();
    let module = engine
        .load(&wasm, &hd_cache::MemoryStore::default())
        .unwrap();
    let output = Sink::default();
    let errors = Sink::default();
    let io = HostIo {
        out: Box::new(output.clone()),
        err: Box::new(errors.clone()),
        input: None,
        process: false,
    };
    let mut instance: Box<dyn Instance> =
        Box::new(engine.instantiate_with(&module, &setup, io).unwrap());
    assert_eq!(instance.init().status(), if trap { 3 } else { 0 });
    assert_eq!(
        hd_run::drive(instance.as_mut(), 5).status(),
        if trap { 3 } else { 7 }
    );
    assert_eq!(*errors.0.lock().unwrap(), expected.as_bytes());
    assert_eq!(*output.0.lock().unwrap(), b"core-parity\n");
    peer_closed
        .recv_timeout(Duration::from_secs(3))
        .expect("guest socket owner stops while its ended instance remains alive");
    drop(instance);
}
