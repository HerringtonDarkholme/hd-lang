//! The hd program that serves the calls of an instance which may not make them
//! itself (`hd_host::served`), as `hd` offers it: a program that embeds the engine
//! has to.

use std::path::PathBuf;
use std::sync::OnceLock;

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
        let kept = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        hd_host::testing::serving::image(&build(&[], &wanted).module(), kept).expect("an image")
    });
    Native::open(made)
}
