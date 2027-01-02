use hd_host::internals::NativeInstanceExt;
use hd_host::{EngineConfig, NativeEngine};

use crate::guest::{Do, Guest, ValType};

/// An embedder's run of the program `file`, and what it prints.
fn started(
    engine: &NativeEngine,
    file: &[u8],
) -> (
    hd_host::NativeInstance,
    hd_host::internals::Shared,
    hd_host::internals::Shared,
) {
    let program = engine.load(file).unwrap();
    let out = hd_host::internals::Shared::default();
    let err = hd_host::internals::Shared::default();
    let setup = hd_run::HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: "host-calls".into(),
    };
    let io = hd_host::HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
        process: false,
    };
    let instance = engine.instantiate_with(&program, &setup, io).unwrap();
    (instance, out, err)
}

#[test]
fn malformed_reply_shapes_fail_before_output_or_filesystem_effects() {
    use hd_run::{Instance, Outcome};

    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let path = root.path().join("must-not-be-created");
    let mut request = hd_host::internals::codec::Enc::default();
    request
        .str(path.to_str().unwrap())
        .str("must-not-be-written");
    let marker = b"must-not-be-output";
    let engine = NativeEngine::new(EngineConfig::default()).unwrap();
    let request = request.done().to_vec().leak();
    for (module, name, payload, results) in [
        (
            "hd:Console",
            "write_sync",
            marker.as_slice(),
            vec![ValType::F64],
        ),
        (
            "hd:Console",
            "write_sync",
            marker.as_slice(),
            vec![ValType::I32, ValType::I32],
        ),
        ("hd:rt", "stderr", marker.as_slice(), vec![ValType::I32]),
        ("hd:rt", "stderr", marker.as_slice(), vec![ValType::F64]),
        (
            "hd:FsWrite",
            "write_text.start",
            &*request,
            vec![ValType::I64],
        ),
        (
            "hd:FsWrite",
            "write_text.start",
            &*request,
            vec![ValType::I32, ValType::F64],
        ),
        (
            "hd:Process",
            "run.start",
            marker.as_slice(),
            vec![ValType::I32],
        ),
        (
            "hd:Http",
            "send.start",
            marker.as_slice(),
            vec![ValType::I32],
        ),
        (
            "hd:Net",
            "connect.start",
            marker.as_slice(),
            vec![ValType::I32],
        ),
        (
            "hd:Clock",
            "sleep.start",
            marker.as_slice(),
            vec![ValType::I32],
        ),
        (
            "hd:ConsoleInput",
            "read_line.start",
            marker.as_slice(),
            vec![ValType::I32],
        ),
        (
            "hd:rt",
            "block",
            marker.as_slice(),
            vec![ValType::I32, ValType::I32],
        ),
    ] {
        let mut init = vec![Do::Bytes(payload), Do::Call(0)];
        init.extend(results.iter().map(|_| Do::Drop));
        let file = Guest {
            imports: &[(module, name, &[ValType::I64, ValType::I64], &results)],
            init: &init,
            ..Guest::default()
        }
        .file();
        let (mut instance, out, err) = started(&engine, &file);
        assert!(
            matches!(instance.init(), Outcome::Panic { .. }),
            "{module} {name}"
        );
        // A rejected shape must cause no provider effects at all, not
        // merely empty output: no queued work, no process spawn, no
        // sleep armed, no reader thread, no socket opened.
        assert!(!instance.host().waiting(), "{module} {name}");
        assert!(out.take().is_empty(), "{module} {name}");
        let error = String::from_utf8(err.take()).unwrap();
        assert!(error.starts_with("panic: host-contract:"), "{error}");
        assert!(!error.contains("must-not-be-output"), "{error}");
        assert!(!path.exists(), "{module} {name}");
    }
}

/// A program that prints what `wake` gives it.
fn woken(wake: &[Do]) -> Vec<u8> {
    Guest {
        imports: &[("hd:rt", "stderr", &[ValType::I64, ValType::I64], &[])],
        wake,
        status: 85,
        ..Guest::default()
    }
    .file()
}

#[test]
fn wake_delivers_the_supplied_batch_without_a_completed_preload() {
    use hd_run::{Instance, Outcome};
    use std::task::Poll;
    let engine = NativeEngine::new(EngineConfig::default()).unwrap();
    let (mut instance, _, err) = started(&engine, &woken(&[Do::Reply, Do::Call(0)]));
    assert_eq!(instance.init(), Outcome::Exit(0));
    // Do not call completed(): these are supplied or recorded handles.
    instance.wake(&[41, 42]);
    assert_eq!(err.take(), [41, 0, 0, 0, 42, 0, 0, 0]);
    assert_eq!(instance.poll(), Poll::Ready(Outcome::Exit(85)));
}

/// An empty batch wakes the program too.
#[test]
fn an_empty_wake_batch_is_delivered() {
    use hd_run::{Instance, Outcome};
    let engine = NativeEngine::new(EngineConfig::default()).unwrap();
    let wake = [Do::Bytes(b"woken"), Do::Call(0)];
    let (mut instance, _, err) = started(&engine, &woken(&wake));
    assert_eq!(instance.init(), Outcome::Exit(0));
    instance.wake(&[]);
    assert_eq!(err.take(), b"woken");
}

#[test]
fn refuses_what_is_no_program_and_imports_not_on_native() {
    let e = NativeEngine::new(EngineConfig::default()).expect("engine");
    assert!(e.load(b"not wasm").is_err());
    // The test-runner providers have not been ported yet.
    let file = Guest {
        imports: &[("hd:TestRunner", "temp_dir", &[], &[])],
        ..Guest::default()
    }
    .file();
    let msg = match e.load(&file) {
        Err(hd_run::LoadError::Engine(msg)) => msg,
        Err(hd_run::LoadError::NotHd(why)) => panic!("{why}"),
        Ok(_) => panic!("an import not on `native` loads"),
    };
    assert!(
        msg.contains("`TestRunner`") && msg.contains("not yet on `native`"),
        "{msg}"
    );
}
