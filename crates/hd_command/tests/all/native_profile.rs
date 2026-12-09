//! Profile builds add native symbol names while ordinary release bytes stay
//! unchanged, including when both modes reuse the same stored artifacts.
use std::path::Path;
use std::time::Duration;

use hd_testkit::Scratch;

fn build(root: &Path, profiler: Option<&str>, native: bool) -> Vec<u8> {
    let mut command = crate::hd_cmd(root, &root.with_extension("cache"));
    command.env("HD_JOBS", "2").args(["build", "--release"]);
    if native {
        command.args(["--engine", "wasmtime"]);
    } else {
        command.args(["--format", "wasm"]);
    }
    if let Some(profiler) = profiler {
        command.env("HD_PROFILE", profiler);
    }
    // One child per fixed build mode, bounded across startup and compilation.
    let out = hd_testkit::cdylib::output_within(command, Duration::from_secs(60))
        .expect("build finishes");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let output = root.join(if native {
        "build/release/shop.cwasm"
    } else {
        "build/release/shop.wasm"
    });
    assert!(
        !output.with_extension("wat").exists(),
        "profiling does not request WAT"
    );
    std::fs::read(output).expect("built module")
}

fn sections_without_names(wasm: &[u8]) -> Vec<(u8, Vec<u8>)> {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .filter_map(|payload| {
            let payload = payload.expect("valid module");
            if matches!(&payload, wasmparser::Payload::CustomSection(c) if c.name() == "name") {
                return None;
            }
            payload.as_section().map(|(id, range)| {
                let start = usize::try_from(range.start).expect("in-memory section start");
                let end = usize::try_from(range.end).expect("in-memory section end");
                (id, wasm[start..end].to_vec())
            })
        })
        .collect()
}

fn function_names(wasm: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CustomSection(c) = payload.expect("valid module")
            && let wasmparser::KnownCustom::Name(section) = c.as_known()
        {
            for subsection in section {
                if let wasmparser::Name::Function(functions) = subsection.expect("name subsection")
                {
                    names
                        .extend(functions.map(|name| name.expect("function name").name.to_owned()));
                }
            }
        }
    }
    names
}

fn package(name: &str) -> Scratch {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(
        root.join("hd.toml"),
        "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n",
    )
    .expect("manifest");
    std::fs::write(
        root.join("src/main.hd"),
        include_str!("programs/build_wat/main.hd"),
    )
    .expect("main");
    root
}

#[test]
fn profile_builds_name_functions_without_changing_default_release_bytes() {
    let root = package("native-profile-names");
    let plain = build(&root, None, false);
    assert!(
        function_names(&plain).is_empty(),
        "default release remains stripped"
    );
    for profiler in ["perfmap", "jitdump", "perfmap"] {
        let named = build(&root, Some(profiler), false);
        assert!(
            function_names(&named)
                .iter()
                .any(|name| name == "shop.main.main")
        );
        assert_eq!(
            sections_without_names(&named),
            sections_without_names(&plain),
            "only the native function-name section differs"
        );
    }
    assert_eq!(
        build(&root, None, false),
        plain,
        "profiled cache entries must not alter default release bytes"
    );
}

/// The native envelope and serialized Wasmtime image are default-byte stable
/// after a named build reuses the same compiler and per-function caches.
#[cfg(all(feature = "wasmtime", unix))]
#[test]
fn named_native_build_does_not_change_default_cwasm_bytes() {
    let root = package("native-profile-cwasm");
    let plain = build(&root, None, true);
    let named = build(&root, Some("perfmap"), true);
    assert_ne!(named, plain, "native profile image must retain names");
    assert_eq!(
        build(&root, None, true),
        plain,
        "default native release bytes remain identical"
    );
}
