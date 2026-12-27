use hd_run_wasmtime::internals::process::native::{Output, Request};
use hd_run_wasmtime::internals::runtime::reactor::{Done, Reactor, Work};
use std::io;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// A request for `name` with `argv` and `input`.
fn request(name: &str, argv: &[String], input: &[u8]) -> Request {
    let mut request = Request::default();
    request.program = name.into();
    request.name = name.into();
    request.argv = argv.to_vec();
    request.input = input.to_vec();
    request
}

/// Offloads the run of `request` onto the `hd-io` runtime, as `.start`
/// does, and returns the operation's handle.
fn offload(reactor: &mut Reactor, request: Request) -> i32 {
    reactor.offload(request.run()).expect("offloads")
}

/// Waits for the operation `h` to complete and takes its result, as
/// `block` and `.finish` do.
fn finished(reactor: &mut Reactor, h: i32) -> Done {
    // An earlier `due` may already have completed `h` with another handle.
    while !reactor.is_completed(h) && !reactor.due().contains(&h) {
        assert!(reactor.wait(), "the run is pending");
    }
    match reactor.remove(h).map(|op| op.work) {
        Some(Work::Offloaded(Some(done))) => done,
        _ => panic!("the run has no result"),
    }
}

/// The run of a finished operation.
fn ran(done: Done) -> hd_run_wasmtime::internals::process::native::Ran {
    match done {
        Done::Process(ran) => ran,
        _ => panic!("the operation is not a run"),
    }
}

/// Runs `request` to its end through the reactor.
fn run(request: Request) -> io::Result<Output> {
    let mut reactor = Reactor::new(None);
    let h = offload(&mut reactor, request);
    ran(finished(&mut reactor, h)).into_result()
}
