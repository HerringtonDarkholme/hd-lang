//! One REPL session on `native` and on Node: the JS host's session
//! (`host/core.ts`, `createSession`) runs the same inputs with the same
//! transcript.
//!
//! The session runs here first. Each input's session program for Node, its text and
//! transcript go to a scratch directory, where the hd `repl-parity` task checks
//! them through the Node host adapter. It then rebuilds the Node session over its
//! own journal: the rebuild makes no host call, prints nothing, leaves its journal
//! as it was but for the module hashes (it runs every input from one linked base),
//! and goes on live: a later input reads the rebuilt bindings.

use std::path::{Path, PathBuf};

use super::{Linked, repl, text, with_session};
use hd_run::Outcome;
use hd_testkit::Scratch;

/// Bindings, a function, a value, a clock read, a sleep, a line longer
/// than a request's 8 inline bytes, a panic, and inputs that use earlier
/// bindings.
const INPUTS: [&str; 10] = [
    "use std.time.{now, sleep, Duration}\n",
    "rate := +3\n",
    include_str!("programs/repl/session_parity_inputs.hd"),
    "price(+2)\n",
    "started := now().unix_milliseconds()\n",
    "started > 0\n",
    "sleep!(Duration.milliseconds(+1))\n",
    "println(\"five cost ${price(+5)}\")\n",
    "x := [+1][3]\n",
    "price(+5) + rate\n",
];

/// The input each engine runs after its rebuild.
const AFTER: &str = "println(price(+1))\n";

/// Writes `bytes` to the file `name` in `dir`.
fn write(dir: &Path, name: &str, bytes: &[u8]) {
    std::fs::write(dir.join(name), bytes).expect("writes");
}

/// Writes one input that ran as `N.hd`, `N.wasm`, `N.status`, `N.out`
/// and `N.err`: its text, its session program, status and output.
fn write_input(
    dir: &Scratch,
    number: u32,
    source: &str,
    wasm: &[u8],
    ran: (Outcome, String, String),
) {
    let (outcome, out, err) = ran;
    let status = outcome.status();
    write(dir, &format!("{number}.hd"), source.as_bytes());
    write(dir, &format!("{number}.wasm"), wasm);
    write(
        dir,
        &format!("{number}.status"),
        status.to_string().as_bytes(),
    );
    write(dir, &format!("{number}.out"), out.as_bytes());
    write(dir, &format!("{number}.err"), err.as_bytes());
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/hd-tools.sh")
}

#[test]
fn a_session_runs_and_replays_the_same_on_node() {
    let dir = Scratch::new(&std::env::temp_dir().to_string_lossy(), "hd-repl-parity");
    let mut numbers = Vec::new();
    with_session(|session, io| {
        let mut repl = repl(session);
        // What the modules for Node hold for the next one.
        let mut deltas = Vec::new();
        for input in INPUTS {
            let built = repl.build(input);
            let number = built.number;
            let Linked { wasm, delta } = repl.build_from("dev", (number, number), &deltas);
            deltas.push(delta);
            let outcome = repl.run(built);
            write_input(
                &dir,
                number,
                input,
                &wasm,
                (outcome, text(&io.out), text(&io.err)),
            );
            numbers.push(number);
        }
        let after = repl.build(AFTER);
        let number = after.number;
        let wasm = repl.build_from("dev", (number, number), &deltas).wasm;
        let outcome = repl.run(after);
        write_input(
            &dir,
            number,
            AFTER,
            &wasm,
            (outcome, text(&io.out), text(&io.err)),
        );
        write(&dir, "after", number.to_string().as_bytes());
        let last = *numbers.last().expect("inputs");
        // The rebuild's base: every input above in one linked module, and
        // what it holds for the input after it.
        let base = repl.build_from("dev", (1, last), &[]);
        write(&dir, "base.wasm", &base.wasm);
        let next = repl.build_from("dev", (number, number), std::slice::from_ref(&base.delta));
        write(&dir, "after-rebuilt.wasm", &next.wasm);
    });
    let inputs: Vec<String> = numbers.iter().map(u32::to_string).collect();
    write(&dir, "inputs", inputs.join("\n").as_bytes());

    let node = std::process::Command::new("bash")
        // The task runs the released tool compiler; the parent's HD_STD
        // belongs to the compiler under test, not that stage0 executable.
        .env_remove("HD_STD")
        // Windows looks for a program in its own folder, where `bash` is WSL's,
        // before PATH, unless the child is given a PATH.
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .arg(script().to_string_lossy().replace('\\', "/"))
        .arg("repl-parity")
        .arg(".")
        .current_dir(dir.path())
        .output()
        .expect("the hd parity task runs");
    assert!(
        node.status.success(),
        "{}{}",
        String::from_utf8_lossy(&node.stdout),
        String::from_utf8_lossy(&node.stderr)
    );
    let said = String::from_utf8_lossy(&node.stdout);
    assert!(said.starts_with("repl parity: 10 inputs"), "{said}");
}
