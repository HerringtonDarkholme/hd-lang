use crate::process_wire;
use hd_run::{Grants, Limit};
use hd_run_wasmtime::internals::abi::{Command, ProcessError};
use hd_run_wasmtime::internals::codec::{Enc, Wire};
use hd_run_wasmtime::internals::process::native::{Output, Request, Start, finish, start};
use hd_run_wasmtime::internals::runtime::reactor::{Done, Reactor, Work};
use std::io;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// A request for `name` with `argv` and `input`.
fn request(name: &str, argv: &[String], input: &[u8]) -> Request {
    Request {
        stdout: None,
        stderr: None,
        inherit: false,
        program: name.into(),
        name: name.into(),
        argv: argv.to_vec(),
        input: input.to_vec(),
        env: Vec::new(),
        env_cleared: false,
        cwd: None,
    }
}

/// The encoded arguments of `Process.run` for `name` and `argv`, with no
/// environment pairs, directory or input.
fn call(name: &str, argv: &[&str]) -> Vec<u8> {
    let command = Command {
        stdout: None,
        stderr: None,
        program: name.into(),
        args: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        env: Vec::new(),
        env_cleared: false,
        current_dir: None,
        stdin: String::new(),
        stdin_bytes: None,
        input: None,
    };
    let mut e = Enc::default();
    command.enc(&mut e);
    e.done().to_vec()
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

/// `run.start` then, when it runs a child, `run.finish`: the encoded result.
fn process(bytes: &[u8], grants: &Grants) -> Vec<u8> {
    match start(bytes, grants, None).expect("the arguments decode") {
        Start::Refused(e) => e.into_bytes(),
        Start::Run(request) => {
            let mut reactor = Reactor::new(None);
            let h = offload(&mut reactor, *request);
            finish(ran(finished(&mut reactor, h))).into_bytes()
        }
    }
}

#[test]
fn process_grant_precedes_spawn_and_missing_program_is_not_found() {
    let args = call("hd-no-such-program-for-process-test", &[]);
    let grants = Grants::with_limits(vec![("Process".into(), Limit::Entries(vec![]))]);
    assert_eq!(
        process(&args, &grants),
        process_wire::error(ProcessError::NotGranted)
    );
    assert_eq!(
        process(&args, &Grants::default()),
        process_wire::error(ProcessError::NotFound {
            program: "hd-no-such-program-for-process-test".into()
        })
    );
}

#[test]
fn process_invalid_names_and_arguments_are_typed_errors() {
    for (name, argv, expected) in [
        ("a\0b", vec![], "program name contains a NUL byte"),
        (
            "sh",
            vec!["first", "a\0b"],
            "process argument 1 contains a NUL byte",
        ),
    ] {
        let args = call(name, &argv);
        assert_eq!(
            process(&args, &Grants::default()),
            process_wire::error(ProcessError::Other {
                message: expected.into()
            })
        );
        let denied = Grants::with_limits(vec![("Process".into(), Limit::Deny)]);
        assert_eq!(
            process(&args, &denied),
            process_wire::error(ProcessError::NotGranted)
        );
    }
    assert_eq!(
        process(&call("", &[]), &Grants::default()),
        process_wire::error(ProcessError::NotFound {
            program: String::new()
        })
    );
}

/// A command with an environment name or value, or a directory, that a
/// child cannot take is refused with a typed error, and a directory that
/// does not exist is not read as a missing program.
#[test]
fn process_invalid_environment_and_directory_are_typed_errors() {
    let other = |message: &str| {
        process_wire::error(ProcessError::Other {
            message: message.into(),
        })
    };
    let with = |env: &[(&str, &str)], dir: Option<&str>| {
        let command = Command {
            stdout: None,
            stderr: None,
            program: "sh".into(),
            args: Vec::new(),
            env_cleared: false,
            env: env
                .iter()
                .map(|(name, value)| ((*name).to_owned(), Some((*value).to_owned())))
                .collect(),
            current_dir: dir.map(|dir| hd_run_wasmtime::internals::abi::Path(dir.into())),
            stdin: String::new(),
            stdin_bytes: None,
            input: None,
        };
        let mut e = Enc::default();
        command.enc(&mut e);
        process(e.done(), &Grants::default())
    };
    assert_eq!(
        with(&[("A", "1"), ("B=C", "2")], None),
        other("process environment name 1 is empty or holds = or a NUL byte")
    );
    assert_eq!(
        with(&[("", "1")], None),
        other("process environment name 0 is empty or holds = or a NUL byte")
    );
    assert_eq!(
        with(&[("A", "a\0b")], None),
        other("process environment value 0 contains a NUL byte")
    );
    assert_eq!(
        with(&[], Some("a\0b")),
        other("working directory contains a NUL byte")
    );
    assert_eq!(
        with(&[], Some("hd-no-such-directory-for-process-test")),
        other("working directory not found: hd-no-such-directory-for-process-test")
    );
}

#[test]
fn output_destinations_check_both_grants_before_starting() {
    use hd_run_wasmtime::internals::abi::{Path as HostPath, ProcessError, ProcessOutput, Stdio};
    use hd_run_wasmtime::internals::codec::Dec;
    let dir = tempfile::tempdir().unwrap();
    // Grants and resolved destinations both use paths without Windows verbatim prefixes.
    let root = hd_run::canonicalize(dir.path()).unwrap();
    let allowed = root.join("allowed");
    let grants = Grants::with_limits([(
        "FsWrite".into(),
        Limit::Entries(vec![allowed.display().to_string()]),
    )]);
    for stdout in ["allowed", "first-denied"] {
        let command = Command {
            program: "hd-process-must-not-start".into(),
            args: vec![],
            env: vec![],
            env_cleared: false,
            current_dir: None,
            stdin: String::new(),
            stdin_bytes: None,
            input: None,
            stdout: Some(Stdio::Append {
                path: HostPath(stdout.into()),
            }),
            stderr: Some(Stdio::Append {
                path: HostPath("second-denied".into()),
            }),
        };
        let mut encoded = Enc::default();
        command.enc(&mut encoded);
        let Start::Refused(result) = start(encoded.done(), &grants, Some(&root)).unwrap() else {
            panic!("ungranted output started a process");
        };
        let decoded =
            Result::<ProcessOutput, ProcessError>::dec(&mut Dec::new(result.done())).unwrap();
        assert_eq!(
            decoded,
            Err(ProcessError::OutputNotGranted {
                path: if stdout == "allowed" {
                    "second-denied"
                } else {
                    stdout
                }
                .into(),
            })
        );
        assert!(
            !allowed.exists(),
            "both grants precede either destination open"
        );
    }
}

#[test]
fn process_environment_removal_and_clear_only_affect_the_child() -> io::Result<()> {
    let node = hd_testkit::node::command()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let before = std::env::var_os("PATH");
    let mut selected = request(&node, &["-e".into(), "process.stdout.write(JSON.stringify({path:Object.hasOwn(process.env,'PATH'),value:process.env.HD_PROCESS_ENV_EDIT}))".into()], &[]);
    selected.env = vec![
        ("PATH".into(), None),
        ("HD_PROCESS_ENV_EDIT".into(), Some("first".into())),
        ("HD_PROCESS_ENV_EDIT".into(), None),
        ("HD_PROCESS_ENV_EDIT".into(), Some("last".into())),
    ];
    let (stdout, stderr, status, _) = run(selected)?;
    assert_eq!(stdout, br#"{"path":false,"value":"last"}"#);
    assert!(stderr.is_empty());
    assert_eq!(status, 0);
    assert_eq!(std::env::var_os("PATH"), before);

    let mut selected = request(&node, &["-e".into(), "process.stdout.write(JSON.stringify({path:Object.hasOwn(process.env,'PATH'),only:process.env.ONLY}))".into()], &[]);
    selected.env_cleared = true;
    selected.env = vec![("ONLY".into(), Some("child".into()))];
    let (stdout, stderr, status, _) = run(selected)?;
    assert_eq!(stdout, br#"{"path":false,"only":"child"}"#);
    assert!(stderr.is_empty());
    assert_eq!(status, 0);
    assert_eq!(std::env::var_os("PATH"), before);
    Ok(())
}
