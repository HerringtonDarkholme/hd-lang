use hd_run::{Grants, HostSetup, Limits, Outcome};
use hd_run_wasmtime::{EngineConfig, HostIo};

fn spinning_start() -> Vec<u8> {
    use wasm_encoder::{
        BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction,
        Module, StartSection, TypeSection, ValType,
    };
    let mut types = TypeSection::new();
    types.ty().function([], []);
    types.ty().function([], [ValType::I32]);
    let mut functions = FunctionSection::new();
    functions.function(0).function(0).function(1);
    let mut exports = ExportSection::new();
    exports
        .export("hd.init", ExportKind::Func, 1)
        .export("hd.poll", ExportKind::Func, 2);
    let mut code = CodeSection::new();
    let mut hot = Function::new([]);
    hot.instruction(&Instruction::Loop(BlockType::Empty))
        .instruction(&Instruction::Br(0))
        .instruction(&Instruction::End)
        .instruction(&Instruction::End);
    code.function(&hot);
    let mut init = Function::new([]);
    init.instruction(&Instruction::End);
    code.function(&init);
    let mut poll = Function::new([]);
    poll.instruction(&Instruction::I32Const(1))
        .instruction(&Instruction::End);
    code.function(&poll);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&exports)
        .section(&StartSection { function_index: 0 })
        .section(&code);
    module.finish()
}

/// The name of its spinning function.
fn symbols() -> hd_base::HashMap<u32, String> {
    std::iter::once((0, "hot_named_start".to_owned())).collect()
}

fn setup() -> HostSetup {
    HostSetup {
        grants: Grants::default(),
        limits: Limits {
            wall_ms: Some(40),
            ..Limits::default()
        },
        args: Vec::new(),
        program: "profile-test".into(),
    }
}

fn io() -> HostIo {
    HostIo {
        out: Box::new(std::io::sink()),
        err: Box::new(std::io::sink()),
        input: None,
    }
}

#[test]
#[allow(unsafe_code)]
fn sampling_covers_start_functions_and_keeps_deadlines_for_wasm_and_native()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let wasm = spinning_start();
    let symbols = symbols();
    let mut host = setup();
    host.program = "<wasm function 0>".into();
    for native in [false, true] {
        let output = dir.path().join(if native {
            "native.json"
        } else {
            "profile.json"
        });
        let outcome = if native {
            let code = hd_run_wasmtime::precompile(&wasm, 1, true)?;
            let bytes = hd_run::artifact::encode(code, &wasm, hd_base::Hash128(0))?;
            let artifact = dir.path().join("native.cwasm");
            std::fs::write(&artifact, &bytes)?;
            let image = hd_run::artifact::Native::open(&artifact)?;
            // SAFETY: this test just produced the image. Output is published
            // by replacement, so profiling never changes the mapped bytes.
            let options = hd_run_wasmtime::RunOptions {
                sample: Some((&output, &symbols)),
                ..Default::default()
            };
            let result = unsafe { hd_run_wasmtime::run_native(&image, &host, io(), &options) }?;
            assert_eq!(
                std::fs::read(&artifact)?,
                bytes,
                "native artifact unchanged"
            );
            result
        } else {
            let options = hd_run_wasmtime::RunOptions {
                sample: Some((&output, &symbols)),
                ..Default::default()
            };
            hd_run_wasmtime::run_wasm(EngineConfig::default(), &wasm, &host, io(), &options)?
        };
        assert!(
            matches!(outcome, Outcome::Panic { .. }),
            "deadline: {outcome:?}"
        );
        let text = std::fs::read_to_string(&output)?;
        let profile: serde_json::Value = serde_json::from_str(&text)?;
        assert!(
            text.contains("hot_named_start"),
            "function symbols retained"
        );
        let thread = &profile["threads"][0];
        let resource = thread["resourceTable"]["name"][0]
            .as_u64()
            .ok_or("resource name")?;
        assert_eq!(
            thread["stringArray"][usize::try_from(resource)?],
            "<wasm function 0>",
            "module label is not a function name"
        );
        let labels = thread["funcTable"]["name"]
            .as_array()
            .ok_or("function names")?;
        let mut named = false;
        for label in labels {
            let index = usize::try_from(label.as_u64().ok_or("function name index")?)?;
            named |= thread["stringArray"][index] == "hot_named_start";
        }
        assert!(
            named,
            "sampled function name resolves through its table reference"
        );
        assert!(
            profile["threads"][0]["samples"]["length"]
                .as_u64()
                .ok_or("sample count")?
                > 0
        );
    }
    Ok(())
}

#[test]
fn a_failed_profile_start_preserves_the_previous_output() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let output = dir.path().join("profile.json");
    let symbols = symbols();
    std::fs::write(&output, "previous profile")?;
    let options = hd_run_wasmtime::RunOptions {
        sample: Some((&output, &symbols)),
        ..Default::default()
    };
    let result = hd_run_wasmtime::run_wasm(
        EngineConfig::default(),
        b"\0asm\x01\0\0\0",
        &setup(),
        io(),
        &options,
    );
    assert!(result.is_err(), "missing hd entry points");
    assert_eq!(std::fs::read_to_string(&output)?, "previous profile");
    assert_eq!(
        std::fs::read_dir(dir.path())?.count(),
        1,
        "no abandoned temporary file"
    );
    Ok(())
}

#[test]
#[allow(unsafe_code)]
fn sampling_never_truncates_a_mapped_input_when_it_is_the_output()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let output = dir.path().join("native.cwasm");
    let wasm = spinning_start();
    let code = hd_run_wasmtime::precompile(&wasm, 1, true)?;
    let bytes = hd_run::artifact::encode(code, &wasm, hd_base::Hash128(0))?;
    std::fs::write(&output, &bytes)?;
    let image = hd_run::artifact::Native::open(&output)?;
    let symbols = symbols();
    // SAFETY: this test produced the image; publication never truncates it.
    let options = hd_run_wasmtime::RunOptions {
        sample: Some((&output, &symbols)),
        ..Default::default()
    };
    let result = unsafe { hd_run_wasmtime::run_native(&image, &setup(), io(), &options) };
    #[cfg(windows)]
    {
        assert!(
            result.is_err(),
            "Windows refuses replacement of a mapped image"
        );
        assert_eq!(std::fs::read(&output)?, bytes, "input bytes preserved");
        assert_eq!(
            std::fs::read_dir(dir.path())?.count(),
            1,
            "temporary output removed"
        );
    }
    #[cfg(not(windows))]
    {
        let outcome = result?;
        assert!(matches!(outcome, Outcome::Panic { .. }));
        let profile: serde_json::Value = serde_json::from_slice(&std::fs::read(&output)?)?;
        assert!(
            profile["threads"][0]["samples"]["length"]
                .as_u64()
                .ok_or("samples")?
                > 0
        );
    }
    Ok(())
}

/// A plain run's image has no epoch checks (#2881): a run that samples it
/// or has a time limit is refused before it starts, and says why.
#[test]
#[allow(unsafe_code)]
fn a_plain_image_refuses_sampling_and_a_time_limit() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    let wasm = spinning_start();
    let code = hd_run_wasmtime::precompile(&wasm, 1, false)?;
    let artifact = dir.path().join("plain.cwasm");
    std::fs::write(
        &artifact,
        hd_run::artifact::encode(code, &wasm, hd_base::Hash128(0))?,
    )?;
    let image = hd_run::artifact::Native::open(&artifact)?;
    let profile = dir.path().join("profile.json");
    let symbols = symbols();
    let sampled = hd_run_wasmtime::RunOptions {
        sample: Some((&profile, &symbols)),
        ..Default::default()
    };
    // SAFETY: this test produced the image and never changes it.
    for (options, limited) in [
        (&sampled, false),
        (&hd_run_wasmtime::RunOptions::default(), true),
    ] {
        let mut host = setup();
        if !limited {
            host.limits.wall_ms = None;
        }
        let refused = unsafe { hd_run_wasmtime::run_native(&image, &host, io(), options) };
        let Err(message) = refused else {
            return Err(format!("ran: {refused:?}").into());
        };
        assert!(message.contains("built without the checks"), "{message}");
    }
    Ok(())
}
