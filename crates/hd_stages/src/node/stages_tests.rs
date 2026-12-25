//! The Node runner on the real syntax stage and on processes that fail.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::{Given, StageRunner as _};
use hd_base::SliceSort as _;

use super::{NodeStages, host_key, lock, write_host};
use crate::Program;

/// A folder of this test process, for the stage's module and the host.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hd-node-stage-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The syntax stage, written once for the binary.
fn module() -> &'static Path {
    static MODULE: OnceLock<PathBuf> = OnceLock::new();
    MODULE.get_or_init(|| {
        let path = folder("module").join("syntax.wasm");
        std::fs::write(&path, crate::SYNTAX.unwrap()).unwrap();
        path
    })
}

fn runner(module: &Path, dir: &Path) -> NodeStages {
    NodeStages::new(
        &[(Program::Syntax, module)],
        dir,
        hd_node::binary().as_os_str(),
        |_| (),
    )
}

/// A runner whose process runs `script` in place of the host.
fn running(name: &str, script: &str) -> NodeStages {
    let dir = folder(name);
    let host = dir.join(format!("host-{:032x}", host_key().0));
    std::fs::create_dir_all(&host).unwrap();
    std::fs::write(host.join("package.json"), "{ \"type\": \"module\" }").unwrap();
    std::fs::write(host.join("stage-node.js"), script).unwrap();
    runner(Path::new("none.wasm"), &dir)
}

fn error(stages: &NodeStages, text: &str) -> String {
    match stages.syntax(&Arc::from(text)) {
        Err(why) => why,
        Ok(_) => panic!("the stage must fail"),
    }
}

/// Whether `text` has a syntax error, once the stage's tree holds every byte
/// of it; an error when the stage gives no such tree.
fn parses(stages: &NodeStages, text: &str) -> Result<bool, String> {
    let text: Arc<str> = Arc::from(text);
    let syntax = stages.syntax(&text)?.ok_or("declined")?;
    if !syntax.has_tree() {
        return Err("declined the tree".to_owned());
    }
    let lexed = !syntax.lexed.diagnostics.is_empty();
    let parse = syntax.into_parse(text.as_bytes());
    if parse.tree.reconstruct(&parse.tokens, &text) != *text {
        return Err("the tree is not the text's".to_owned());
    }
    Ok(lexed || !parse.diagnostics.is_empty())
}

#[test]
fn one_process_serves_every_file() {
    let stages = runner(module(), &folder("serves"));
    // Longer than a pipe holds, and cut inside a declaration.
    let source = include_str!("../../../../selfhost/src/syntax/token.hd");
    let long = source.repeat(500_000 / source.len() + 1);
    let cut = source.rfind('(').expect("a call") + 1;
    let texts = [
        ("", false),
        (&source[..cut], true),
        ("x := 'é\n", true),
        (source, false),
        (&long, true),
    ];
    for (text, errors) in texts {
        assert_eq!(parses(&stages, text), Ok(errors), "{} bytes", text.len());
    }
    // A file on another thread waits for the process, and outlives the
    // thread that started it.
    std::thread::scope(|s| {
        for _ in 0..4 {
            // cost: four threads.
            s.spawn(|| assert_eq!(parses(&stages, "let a = 1\n"), Ok(false)));
        }
    });
    let idle = lock(&stages.idle);
    assert_eq!(idle.len(), 1);
}

/// The frames of a script that stands in for the host.
const FRAMES: &str = "import { readSync, writeSync } from 'node:fs';
const read = () => {
  const head = Buffer.alloc(5); readSync(0, head);
  const rest = Buffer.alloc(head.readUInt32LE(1)); if (rest.length) readSync(0, rest);
  return rest.toString();
};
const send = (kind, bytes) => {
  const head = Buffer.alloc(5); head[0] = kind; head.writeUInt32LE(bytes.length, 1);
  writeSync(1, Buffer.concat([head, bytes]));
};
";

/// The emit stage gives one column, its answer; another is an error.
#[test]
fn the_emit_stage_gives_its_one_column() {
    for (name, tag, given) in [
        ("answer", 1, Ok(b"units of link".to_vec())),
        ("other", 2, Err("a column that is not its answer")),
    ] {
        let script = format!(
            "{FRAMES}read(); const request = read();
send(1, Buffer.concat([Buffer.from([{tag}, 0, 0, 0, 1]), Buffer.from('units of ' + request)]));
send(3, Buffer.alloc(0));
while (read());"
        );
        let mut stages = running(name, &script);
        stages.modules = vec![(Program::Emit, PathBuf::from("none.wasm"))];
        match (stages.emit(&Arc::from(&b"link"[..])), given) {
            (Ok(units), Ok(want)) => assert_eq!(units, want),
            (Err(why), Err(want)) => assert!(why.contains(want), "{why}"),
            (got, _) => panic!("{got:?}"),
        }
    }
}

/// What a job's stage asks is answered, and its columns are kept.
#[test]
fn a_job_is_served_until_the_stage_asks_for_the_next() {
    let script = "read();
send(2, Buffer.from('next'));
const job = read();
send(2, Buffer.from('source'));
const answer = read();
send(1, Buffer.concat([Buffer.from([1, 0, 0, 0, 1]), Buffer.from(job + '+' + answer)]));
send(2, Buffer.from('next'));
read();
send(3, Buffer.alloc(0));
while (read());";
    let mut stages = running("served", &format!("{FRAMES}{script}"));
    stages.modules = vec![(Program::Front, PathBuf::from("none.wasm"))];
    let mut front = stages.front().unwrap();
    let mut serve = |request: &str| format!("<{request}>").into_bytes();
    let given = front.run(b"job".to_vec(), Given::Unit(Box::default()), &mut serve);
    let Ok(Given::Unit(columns)) = given else {
        panic!("the job's columns");
    };
    assert_eq!(columns[0].as_deref(), Some(&b"job+<source>"[..]));
}

/// Each instance takes jobs until it is dropped, and its process then takes
/// the next one. The script does what `host/stage-node.ts` does.
#[test]
fn an_instance_takes_jobs_and_leaves_its_process_to_the_next() {
    let script = "while (read()) {
  do send(2, Buffer.from('next')); while (read());
  send(3, Buffer.alloc(0));
}";
    let mut stages = running("jobs", &format!("{FRAMES}{script}"));
    stages.modules = vec![(Program::Front, PathBuf::from("none.wasm"))];
    let mut first = None;
    for _ in 0..2 {
        let mut front = stages.front().unwrap();
        for job in ["a", "another"] {
            let none = Given::Unit(Box::default());
            match front.run(job.into(), none, &mut |_| Vec::new()).unwrap() {
                Given::Unit(columns) => assert!(columns.iter().all(Option::is_none)),
                Given::Syntax(_) => panic!("a unit's job"),
            }
        }
        // Another instance beside it has a process of its own.
        assert!(lock(&stages.idle).is_empty());
        drop(front);
        let id = lock(&stages.idle)[0].child.id();
        assert_eq!(*first.get_or_insert(id), id);
    }
    assert_eq!(lock(&stages.idle).len(), 1);
}

#[test]
fn a_process_that_ends_is_an_error_that_names_the_stage() {
    for (name, script, says) in [
        ("exits", "process.exit(5)", "exit status: 5"),
        ("throws", "throw new Error('broken')", "exit status: 1"),
        (
            "killed",
            "process.kill(process.pid, 'SIGKILL'); setInterval(() => {}, 1000)",
            "its process ended early",
        ),
        ("old", "process.exit(78)", "install Node.js"),
    ] {
        let stages = running(name, script);
        // More than a pipe holds, so the write meets the end as well.
        for text in ["", &"x".repeat(1 << 20)] {
            let why = error(&stages, text);
            assert!(why.starts_with("the `syntax` stage on Node: "), "{why}");
            assert!(cfg!(windows) || why.contains(says), "{name}: {why}");
        }
        assert!(lock(&stages.idle).is_empty());
    }
}

#[test]
fn bytes_that_are_no_frame_are_an_error() {
    let write = |bytes: &str| {
        format!(
            "import {{ writeSync, readSync }} from 'node:fs'; writeSync(1, Uint8Array.from({bytes})); while (readSync(0, new Uint8Array(9)) > 0);"
        )
    };
    for (name, bytes, says) in [
        ("kind", "[9, 255, 255, 255, 255]", "a frame of kind 9"),
        ("untagged", "[1, 2, 0, 0, 0, 0, 0]", "a column with no tag"),
        ("asks", "[2, 0, 0, 0, 0]", "it asks for something"),
        (
            "width",
            "[1, 5, 0, 0, 0, 1, 0, 0, 0, 3, 3, 0, 0, 0, 0]",
            "column 1 of width 3",
        ),
        (
            "tag",
            "[1, 5, 0, 0, 0, 99, 0, 0, 0, 1, 3, 0, 0, 0, 0]",
            "column tag 99",
        ),
        // Four billion bytes that never come: it ends, and allocates none.
        ("short", "[4, 255, 255, 255, 255]", "ended early"),
    ] {
        let script = if name == "short" {
            write(bytes).replace("while (", "if (")
        } else {
            write(bytes)
        };
        let why = error(&running(name, &script), "");
        assert!(why.contains(says), "{name}: {why}");
    }
}

#[cfg(unix)]
#[test]
fn a_dropped_runner_leaves_no_process() {
    let stages = runner(module(), &folder("dropped"));
    parses(&stages, "let a = 1\n").unwrap();
    let id = lock(&stages.idle)[0].child.id();
    let pid = rustix::process::Pid::from_raw(i32::try_from(id).unwrap()).unwrap();
    assert!(rustix::process::test_kill_process(pid).is_ok());
    drop(stages);
    assert!(rustix::process::test_kill_process(pid).is_err());
}

/// Dropping the process kills it while the stage computes, when it reads
/// no end of its input.
#[cfg(unix)]
#[test]
fn a_stage_that_never_ends_dies_with_its_runner() {
    // `hd.init` is `loop br 0 end`, and the module has no import.
    let endless = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0\x03\x02\x01\0\x07\x0b\x01\x07hd.init\0\0\x0a\x09\x01\x07\0\x03\x40\x0c\0\x0b\x0b";
    let dir = folder("endless");
    let path = dir.join("endless.wasm");
    std::fs::write(&path, endless).unwrap();
    let stages = runner(&path, &dir);
    let process = stages.begin(Program::Syntax).unwrap();
    let pid = rustix::process::Pid::from_child(&process.child);
    drop(process);
    assert!(rustix::process::test_kill_process(pid).is_err());
}

#[test]
fn the_host_is_written_whole_once() {
    let dir = folder("host").join("h");
    write_host(&dir).unwrap();
    // cost: one folder of four files.
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_stable();
    let mut want = super::MODULES.map(str::to_owned);
    want.sort_stable();
    assert_eq!(names, want);
    write_host(&dir).unwrap();
}

/// Every `.hd` file of the repository, those with syntax errors included:
/// the stage gives each a tree that holds every byte of it.
#[test]
#[ignore = "reads every hd file of the repository"]
fn no_file_of_the_repository_is_declined() {
    let stages = runner(module(), &folder("repository"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut pending: Vec<PathBuf> = [
        "spec",
        "crates",
        "lib",
        "selfhost/src",
        "selfhost/tests",
        "tools",
        "examples",
        "bench",
        "website",
        "docs",
    ]
    .iter()
    .map(|d| root.join(d))
    .filter(|d| d.exists())
    .collect();
    let (mut files, mut errors, mut bad) = (0, 0, Vec::new());
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            if !path.ends_with("node_modules") && !path.ends_with("build") {
                // cost: the whole repository; an ignored test, run by hand.
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            }
            continue;
        }
        if path.extension().is_none_or(|e| e != "hd") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            println!("not UTF-8: {}", path.display());
            continue;
        };
        files += 1;
        match parses(&stages, &text) {
            Ok(error) => errors += usize::from(error),
            Err(why) => bad.push((path, why)),
        }
    }
    println!(
        "{files} files, {errors} with syntax errors, {} bad",
        bad.len()
    );
    assert!(bad.is_empty(), "{bad:#?}");
}
