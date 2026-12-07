use hd_run_wasmtime::internals::process::native::Request;
use hd_run_wasmtime::internals::runtime::reactor::Done;

#[test]
fn native_stdin_eof_uses_the_shared_spawn_domain() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    hd_testkit::pipe_race::run(
        "pipe_race::native_stdin_eof_uses_the_shared_spawn_domain",
        || {
            let mut request = Request::default();
            request.program = "/bin/cat".into();
            request.name = "cat".into();
            request.input = b"abc\n".to_vec();
            request.env.push(("DYLD_INSERT_LIBRARIES".into(), None));
            let done = runtime
                .block_on(async {
                    tokio::time::timeout(std::time::Duration::from_secs(3), request.run()).await
                })
                .map_err(|e| e.to_string())?;
            let Done::Process(ran) = done else {
                return Err("native run returned another operation".into());
            };
            let (out, err, status, signal) = ran.into_result().map_err(|e| e.to_string())?;
            if out != b"abc\n" || !err.is_empty() || status != 0 || signal.is_some() {
                return Err(format!(
                    "native cat: {out:?}, {err:?}, {status}, {signal:?}"
                ));
            }
            Ok(())
        },
    )
}
