//! The hd program that serves the calls of an instance which may not make them
//! itself (`hd_host::served`), as `hd` offers it: a program that embeds the engine
//! has to.

use std::path::PathBuf;
use std::sync::OnceLock;

use hd_base::Hash128;
use hd_run::artifact::Native;
use hd_testkit::builds::{Wanted, build};

const PROGRAM: &str = include_str!("../../../hd_command/src/engine/served.hd");

/// Offers the program for the rest of the process.
pub fn offer() {
    hd_host::served::offer(image);
}

/// cost: one compile a process.
fn image() -> Result<Native, String> {
    static IMAGE: OnceLock<PathBuf> = OnceLock::new();
    let made = IMAGE.get_or_init(|| {
        let wanted = Wanted {
            files: &[("main.hd", PROGRAM)],
            build: "release native",
            wasm_target: "native",
            positions: true,
            ..Wanted::default()
        };
        let mut wasm = build(&[], &wanted).module();
        hd_run::cut_section(&mut wasm, "hd.inlined");
        hd_run::cut_section(&mut wasm, "hd.names");
        let machine = hd_host::precompile_reusing(&wasm, 2, b"serving", false, true)
            .expect("the program compiles to machine code");
        let image = hd_run::artifact::encode(machine, &wasm, Hash128(1)).expect("an image");
        let at = std::env::temp_dir().join(format!("hd-serving-{}.native", std::process::id()));
        std::fs::write(&at, image).expect("writes the image");
        at
    });
    Native::open(made)
}
