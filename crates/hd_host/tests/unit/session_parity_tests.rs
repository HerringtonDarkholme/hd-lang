//! One REPL session on `native` and on Node: the JS host's session
//! (`host/core.ts`, `createSession`) runs the same session programs with
//! the same transcript, and each engine's journal replays on the other
//! (`hd_run::journal`'s row format).
//!
//! The session runs here first. Each input's session program, its text,
//! transcript and the journal go to a scratch directory, where
//! the hd `repl-parity` task checks them through the Node host adapter,
//! rebuilds a Node session from the native journal and writes the Node
//! session's own journal. A new native session is then rebuilt from
//! that one. Each rebuild makes no host call, prints nothing, records a
//! journal equal to the one it replayed but for the module hashes (a
//! rebuild runs every input from one linked base), and goes on live: a
//! later input reads the rebuilt bindings.

use std::path::{Path, PathBuf};

use super::{Repl, build_linked_input, repl, text, with_session};
use hd_base::EngineTarget::V8;
use hd_host::internals::SessionExt;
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
    let mut base_wasm = Vec::new();
    let mut texts = std::collections::BTreeMap::new();
    // The rebuild's base: every input above in one linked module, and
    // what it holds for the input after it.
    let mut base_added = None;
    with_session(|session, io| {
        let mut repl = repl(session);
        repl.target = V8;
        for input in INPUTS {
            let built = repl.build(input);
            let (number, wasm) = (built.number, built.wasm.clone());
            let outcome = repl.run(built);
            write_input(
                &dir,
                number,
                input,
                &wasm,
                (outcome, text(&io.out), text(&io.err)),
            );
            numbers.push(number);
            texts.insert(number, input.to_owned());
        }
        write(
            &dir,
            "native.journal",
            repl.session.journal().expect("recording"),
        );
        let after = repl.build(AFTER);
        let (number, wasm) = (after.number, after.wasm.clone());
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
        let failed: Vec<u32> = repl.failed().into_iter().filter(|n| *n <= last).collect();
        let start = hd_driver::Session::linked();
        let mut base = build_linked_input(&repl.files, &repl.store, &start, &failed, last, V8);
        assert!(base.diags.is_empty(), "{}", base.render());
        base_wasm = base.wasm.take().expect("the base");
        write(&dir, "base.wasm", &base_wasm);
        let mut metadata = start;
        metadata.add(base.session_added.take().expect("linked metadata"));
        let next = build_linked_input(&repl.files, &repl.store, &metadata, &failed, number, V8);
        assert!(next.diags.is_empty(), "{}", next.render());
        write(
            &dir,
            "after-rebuilt.wasm",
            next.wasm.as_ref().expect("the next input"),
        );
        base_added = Some(metadata);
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
    let journal = std::fs::read(dir.join("node.journal")).expect("the Node journal");

    with_session(|session, io| {
        let mut repl: Repl<'_> = repl(session);
        let sources: Vec<(u32, &str)> = texts.iter().map(|(n, t)| (*n, t.as_str())).collect();
        let rebuilt = repl
            .session
            .run_from(&journal, &base_wasm, &sources)
            .expect("the session rebuilds");
        assert_eq!(rebuilt.kept, numbers, "{:?}", rebuilt.reason);
        assert_eq!(repl.session.host_calls(), 0, "a host call repeated");
        assert_eq!(text(&io.out), "");
        assert_eq!(text(&io.err), "");
        assert_eq!(
            but_modules(repl.session.journal().expect("recording")),
            but_modules(&journal),
            "the rebuilt journal differs from the Node journal it replayed"
        );
        repl.target = V8;
        repl.metadata = base_added.take().expect("the base's metadata");
        repl.next = *numbers.last().expect("inputs");
        for (n, t) in &texts {
            repl.files.insert(&hd_project::repl_file(*n), t);
            // The panicking input stays, hidden from later inputs.
            repl.kept.insert(*n, (t.clone(), !t.contains("[3]")));
        }
        assert_eq!(repl.input(AFTER), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "3\n");
    });
}

/// What `journal` records, with each input's module hash left out.
fn but_modules(journal: &[u8]) -> Vec<super::Event> {
    let (_, rows) = super::decode_journal(journal);
    rows.into_iter()
        .map(|(_, mut event)| {
            if let super::Event::Input { module, .. } = &mut event {
                *module = 0;
            }
            event
        })
        .collect()
}
