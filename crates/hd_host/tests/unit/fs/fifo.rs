//! Special files: a FIFO makes its call a job for the blocking pool
//! (`std-fs.special-file`), and everything else runs inline.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hd_run::Grants;

use crate::fs::test_support::{temp_dir, text_path};
use hd_host::internals::codec::{Dec, Enc};
use hd_host::internals::fs::api::{Job, Start, start};
use hd_testkit::Scratch;

fn fifo(dir: &Scratch) -> String {
    let path = text_path(dir, "fifo");
    crate::test_fifo::make(Path::new(&path));
    path
}

fn begin(method: &str, path: &str, payload: Option<&[u8]>) -> Start {
    let mut args = Enc::default();
    args.str(path);
    if let Some(bytes) = payload {
        args.bytes(bytes);
    }
    start(
        crate::fs::test_support::key(method),
        method,
        args.done(),
        &Grants::default(),
        &hd_host::internals::fs::Sandbox::default(),
        hd_host::internals::fs::api::How::default(),
        &std::env::current_dir().unwrap(),
    )
    .expect("start")
}

fn job(method: &str, path: &str, payload: Option<&[u8]>) -> Box<Job> {
    match begin(method, path, payload) {
        Start::Run(job) => job,
        Start::Ready(_) | Start::Opened(..) | Start::Temporary(_) => {
            panic!("{method} of a FIFO ran inline")
        }
    }
}

fn ready(method: &str, path: &str, payload: Option<&[u8]>) -> Enc {
    match begin(method, path, payload) {
        Start::Ready(encoded) => encoded,
        Start::Run(_) => panic!("{method} of {path} was offloaded"),
        Start::Opened(..) => panic!("{method} of {path} opened a file"),
        Start::Temporary(_) => panic!("{method} of {path} created a temporary directory"),
    }
}

/// Opens the FIFO's other end, so that a call waiting on it goes on.
fn release(path: &str, write: bool) -> fs::File {
    fs::OpenOptions::new()
        .read(!write)
        .write(write)
        .open(path)
        .unwrap()
}

#[test]
fn regular_files_directories_and_missing_paths_run_inline() {
    let dir = temp_dir();
    let file = text_path(&dir, "file");
    fs::write(&file, b"data").unwrap();
    let absent = text_path(&dir, "absent");
    for (method, path, payload) in [
        ("read_bytes", file.as_str(), None),
        ("read_text", file.as_str(), None),
        ("write_bytes", file.as_str(), Some(b"x".as_slice())),
        ("append_text", file.as_str(), Some(b"y".as_slice())),
        ("read_bytes", absent.as_str(), None),
        ("write_text", absent.as_str(), Some(b"z".as_slice())),
        // A directory fails at the read, which is quick.
        ("read_bytes", dir.to_str().unwrap(), None),
        ("list_dir", dir.to_str().unwrap(), None),
    ] {
        ready(method, path, payload);
    }
    assert_eq!(fs::read(&file).unwrap(), b"xy");
    assert_eq!(fs::read(&absent).unwrap(), b"z");
}

#[test]
fn a_fifo_is_a_job_only_for_the_methods_that_open_it() {
    let dir = temp_dir();
    let path = fifo(&dir);
    for (method, payload) in [
        ("read_bytes", None),
        ("read_text", None),
        ("write_bytes", Some(b"x".as_slice())),
        ("write_text", Some(b"x".as_slice())),
        ("append_text", Some(b"x".as_slice())),
        ("append_bytes", Some(b"x".as_slice())),
        ("create", None),
    ] {
        job(method, &path, payload);
    }
    // These never open the FIFO: `stat` and `remove` look at the entry.
    let mut found = Dec::new(ready("stat", &path, None).done()).leb().unwrap();
    assert_eq!(found, 0);
    found = Dec::new(ready("remove", &path, None).done()).leb().unwrap();
    assert_eq!(found, 0);
    assert!(!Path::new(&path).exists());
}

#[test]
fn a_fifo_read_with_a_writer_reads_everything() {
    let dir = temp_dir();
    let path = fifo(&dir);
    let payload: Vec<u8> = (0..=255u8).cycle().take(300_000).collect();
    let reading = job("read_bytes", &path, None);
    let reader = std::thread::spawn(move || reading.run_blocking());
    let mut writer = release(&path, true);
    writer.write_all(&payload).unwrap();
    drop(writer);
    let encoded = reader.join().unwrap();
    let mut dec = Dec::new(encoded.done());
    assert_eq!(dec.leb().unwrap(), 0);
    assert_eq!(dec.bytes().unwrap(), payload);
}

#[test]
fn a_fifo_write_waits_for_a_reader() {
    let dir = temp_dir();
    let path = fifo(&dir);
    let writing = job("write_text", &path, Some(b"through the pipe"));
    let writer = std::thread::spawn(move || writing.run_blocking());
    let mut text = String::new();
    release(&path, false).read_to_string(&mut text).unwrap();
    assert_eq!(text, "through the pipe");
    assert_eq!(writer.join().unwrap().done(), &[0]);
}

#[test]
fn a_fifo_create_waits_for_a_reader_and_opens_it_for_writing() {
    use hd_host::internals::runtime::reactor::Done;
    let dir = temp_dir();
    let path = fifo(&dir);
    let creating = job("create", &path, None);
    let reader_path = path.clone();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        release(&reader_path, false)
            .read_to_string(&mut text)
            .unwrap();
        text
    });
    let Done::Opened(Ok(mut file), ..) = creating.run() else {
        panic!("create of a FIFO did not open it");
    };
    file.write_all(b"into the pipe").unwrap();
    drop(file);
    assert_eq!(reader.join().unwrap(), "into the pipe");
}

#[test]
fn ending_a_waiting_call_returns_at_once_and_leaves_the_thread() {
    use hd_host::internals::runtime::reactor::{Done, Reactor};
    let dir = temp_dir();
    let path = fifo(&dir);
    let waiting = job("read_text", &path, None);
    let finished = Arc::new(AtomicBool::new(false));
    let ends = Arc::clone(&finished);
    let mut reactor = Reactor::new(None);
    let work = move || {
        let done = waiting.run();
        ends.store(true, Ordering::SeqCst);
        done
    };
    let read = reactor.block(None, work, || Done::Test(0)).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        reactor.due().is_empty(),
        "no writer has come, so the read waits"
    );
    let started = Instant::now();
    assert!(reactor.remove(read).is_some());
    assert!(started.elapsed() < Duration::from_secs(2));
    // The lingering thread ends with its call.
    // A writer that opens and closes once can come before the reader's
    // `open` returns, which leaves the reader in `read` for good on macOS.
    // So this keeps opening and closing an end that never blocks until
    // the thread is done; each close ends the read of a reader that is in.
    while !finished.load(Ordering::SeqCst) {
        let end = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        drop(end);
        std::thread::sleep(Duration::from_millis(5));
    }
}
