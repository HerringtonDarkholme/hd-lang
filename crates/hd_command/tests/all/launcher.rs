//! What the program `hd` gets of the process that runs it
//! (`crates/hd_command/src/launcher.rs`), and the commands that it has.

use hd_testkit::Scratch;

/// The lock files that a build of `hd` without Wasmtime gives the program:
/// `host/launcher.ts`, and `hd --launcher` behind it.
#[test]
fn a_program_on_node_locks_files() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "hd-launcher-locks");
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let hd = env!("CARGO_BIN_EXE_hd");
    // Node imports a Windows path only as a `file:` URL.
    let provider = format!(
        "import {{ pathToFileURL }} from \"node:url\";\n\
         const {{ launcher }} = await import(pathToFileURL({:?}).href);\n\
         export default launcher({hd:?}, \"9.8.7\", 3);\n",
        format!("{root}/host/launcher.ts")
    );
    for (file, text) in [
        ("hd.toml", include_str!("programs/launcher/hd.toml")),
        ("src/main.hd", include_str!("programs/launcher/locks.hd")),
        (
            "src/host.hd",
            include_str!("../../../../selfhost/src/host.hd"),
        ),
        ("provider.mjs", &provider),
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        std::fs::write(path, text).expect("write");
    }
    let mut run = crate::hd_cmd(&dir, &dir.with_extension("cache"));
    run.args(["run", "--engine", "node", "--", "own.lock"]);
    let out = run.output().expect("run hd");
    assert_eq!(
        (
            String::from_utf8_lossy(&out.stdout).as_ref(),
            String::from_utf8_lossy(&out.stderr).as_ref(),
        ),
        (include_str!("programs/launcher/locks.txt"), "")
    );
    assert!(out.status.success());
}
