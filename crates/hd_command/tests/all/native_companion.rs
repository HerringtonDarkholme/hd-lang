//! The Rust companion `NAME.host.rs` that `hd build --engine native` writes
//! (`cli.host.package.native-artifact-companion`), compiled here and run with a
//! Rust provider in this process. What a build writes and when is tested in
//! `tests/command/tests/native_companion.hd`.

use std::path::Path;

use hd_testkit::Scratch;

const MANIFEST: &str = "[package]\nname = \"probe\"\n\n[host]\n\"main.Server\" = \"provider.ts\"\n\n[capabilities]\nConsole = true\n\"pkg.main.Server\" = true\n";
const MAIN: &str = include_str!("../command/programs/native_companion/main.hd");

/// `hd build ARGS` in `root`, with its own cache.
fn build(root: &Path, args: &[&str]) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
        .env(
            "HD_CACHE",
            crate::shared_objects(root.with_extension("cache")),
        )
        .env("HD_JOBS", "2")
        .env_remove("HD_ENGINE")
        .env_remove("HD_WAT")
        .current_dir(root)
        .arg("build")
        .args(args)
        .output()
        .expect("run hd");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn package(name: &str, manifest: &str, main: &str) -> Scratch {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(root.join("hd.toml"), manifest).expect("hd.toml");
    std::fs::write(
        root.join("provider.ts"),
        "export default { read() { return 7; }, async wait() { return 8; } };\n",
    )
    .expect("provider");
    std::fs::write(root.join("src/main.hd"), main).expect("main");
    root
}

/// The companion of `MAIN` for a fixed identity: a local trait's identity
/// hashes its package directory, so the one a scratch build writes is this
/// text with that identity.
#[allow(dead_code, clippy::all, clippy::pedantic)]
mod probe {
    hd_testkit::host_binding!("probe");
}

/// A `Server` provider answering 7, and 8 from another thread when the
/// guest waits.
struct Seven;

impl probe::Server for Seven {
    fn read(&mut self) -> hd_host::native::HostResult<i32> {
        Ok(7)
    }

    fn wait(&mut self, _cx: hd_host::native::CallContext<'_>) -> hd_host::native::NativeCall<i32> {
        let (call, completion) = hd_host::native::pending(|| {});
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(10));
            completion.complete(Ok(8));
        });
        hd_host::native::NativeCall::Pending(call)
    }
}

/// Standard output, kept for the test to read.
#[derive(Clone, Default)]
struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("output").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The compiled companion's dispatch, registered as the companion that a build
/// writes registers it: under the built module's identity and module.
fn seven(contract: &hd_host_abi::schema::Contract) -> hd_host::native::Bindings {
    let server = &contract.interfaces[0];
    let encoded = Box::leak(contract.encode().into_boxed_slice());
    let mut bindings = hd_host::native::Bindings::new(encoded);
    let provider: Box<dyn probe::Server> = Box::new(Seven);
    bindings.register_dispatch(
        leak(server.identity.to_string()),
        leak(server.module.clone()),
        Box::new(provider),
        probe::dispatch_Server,
    );
    bindings
}

/// The app manifest consents to the trait (`native-two-keys`): a registration
/// alone grants nothing.
fn consented() -> hd_run::HostSetup {
    let trait_path = "pkg.main.Server".to_owned();
    hd_run::HostSetup {
        grants: hd_run::Grants::with_consent([(trait_path, true)].into_iter().collect()),
        limits: hd_run::Limits::default(),
        args: vec![],
        program: "probe".into(),
    }
}

#[test]
fn the_companion_of_a_native_build_answers_its_guest() {
    use hd_host::{EngineConfig, HostIo, NativeEngine};
    use hd_run::{Instance as _, Outcome};

    let root = package("native-companion-run", MANIFEST, MAIN);
    build(&root, &["--engine", "native"]);
    let out = root.join("build/debug");
    let wasm = std::fs::read(out.join("probe.wasm")).expect("wasm");
    let written = std::fs::read_to_string(out.join("probe.host.rs")).expect("companion");
    let contract = hd_host_abi::schema::from_wasm(&wasm)
        .expect("a valid contract")
        .expect("a package host contract");
    assert_eq!(
        written,
        hd_testkit::native_companion(&contract.encode()).unwrap()
    );
    let [server] = &contract.interfaces[..] else {
        panic!("one host trait: {contract:?}")
    };
    // The same companion, generated for a fixed identity, is the one
    // compiled here.
    let mut fixed = contract.clone();
    fixed.interfaces[0].identity.package = "example.org/probe".into();
    fixed.interfaces[0].identity.version = "1.0.0".into();
    fixed.interfaces[0].module = "hd:pkg:server".into();
    hd_testkit::same_contract("probe", &fixed.encode());
    assert_eq!(
        Some(server.identity.to_string().as_str()),
        written
            .lines()
            .find_map(|l| l.trim().strip_prefix("bindings.register_dispatch(\""))
            .and_then(|l| l.split('"').next())
    );

    let bindings = seven(&contract);
    let engine = NativeEngine::new(EngineConfig::default()).expect("engine");
    let module = engine
        .load(&wasm, &hd_cache::MemoryStore::default())
        .expect("the module loads");
    let stdout = Captured::default();
    let io = HostIo {
        out: Box::new(stdout.clone()),
        err: Box::new(std::io::sink()),
        input: None,
        process: false,
    };
    let setup = consented();
    let mut instance = engine
        .instantiate_with_bindings(&module, &setup, io, bindings)
        .expect("the registered provider loads");
    assert_eq!(instance.init(), Outcome::Exit(0));
    // `wait!` stays pending until its completion, sent from another
    // thread, wakes the instance (`cli.host.package.native-completion-forms`).
    assert_eq!(hd_run::drive(&mut instance, 16), Outcome::Exit(0));
    drop(instance);
    assert_eq!(
        String::from_utf8(stdout.0.lock().expect("output").clone()).expect("utf-8"),
        "7\n8\n"
    );
}

/// The same provider answers a program of OS pointers, whose plain call takes
/// its result from the exchange buffer and no length.
#[test]
#[allow(unsafe_code)]
fn a_program_of_os_pointers_is_answered_too() {
    let root = package("native-companion-os", MANIFEST, MAIN);
    build(&root, &["--engine", "native", "--format", "native"]);
    let path = root.join("build/debug/probe.native");
    let native = hd_run::artifact::Native::open(&path).expect("the program opens");
    let metadata = native.full_metadata().expect("its metadata");
    let contract = hd_host_abi::schema::from_wasm(&metadata)
        .expect("a valid contract")
        .expect("a package host contract");
    let stdout = Captured::default();
    let io = hd_host::HostIo {
        out: Box::new(stdout.clone()),
        err: Box::new(std::io::sink()),
        input: None,
        process: false,
    };
    let bindings = || seven(&contract);
    let options = hd_host::RunOptions {
        bindings: Some(&bindings),
        ..Default::default()
    };
    // SAFETY: the `hd` under test made the image just now, and nothing else
    // writes in its directory.
    let end = unsafe { hd_host::run_native(&native, &consented(), io, &options) };
    assert_eq!(end.expect("the program runs"), hd_run::Outcome::Exit(0));
    assert_eq!(
        String::from_utf8(stdout.0.lock().expect("output").clone()).expect("utf-8"),
        "7\n8\n"
    );
}
