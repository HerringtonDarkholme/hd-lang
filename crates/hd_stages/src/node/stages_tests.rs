//! The Node runner on the real `driver` stage and on processes that fail.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::{StageRunner as _, UnitColumns};
use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};

use super::{NodeStages, host_key, lock, write_host};
use crate::Program;

/// A folder of this test process, for the stage's module and the host.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hd-node-stage-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The `driver` stage from `StageDir::dev()`.
fn module() -> &'static Path {
    static MODULE: OnceLock<PathBuf> = OnceLock::new();
    MODULE.get_or_init(|| {
        let dir = crate::StageDir::dev().unwrap();
        let _ = dir.read(Program::Driver).unwrap();
        dir.path(Program::Driver)
    })
}

fn runner(module: &Path, dir: &Path) -> NodeStages {
    NodeStages::new(
        &[(Program::Driver, module)],
        dir,
        std::ffi::OsStr::new("node"),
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

/// What the stage gives for `job`, on an instance of its own.
fn given(stages: &NodeStages, job: &str) -> Result<UnitColumns, String> {
    let mut stage = stages.tool(Program::Driver)?;
    stage.run(job.into(), &mut |_| Vec::new())
}

/// The message in the report of a diagnostic that says `text`: the stage's
/// job for the reports of a run (`selfhost/src/diag/settled.hd`) with that one
/// and no file.
fn reported(stages: &NodeStages, text: &str) -> Result<String, String> {
    let mut job = Writer::default();
    // No files, no modules and no roots.
    job.bytes.resize(12, 0);
    job.u32(1);
    job.str("syntax-error");
    job.u8(0);
    job.bytes.resize(job.bytes.len() + 12, 0);
    job.str(text);
    // No labels and no fixes.
    job.bytes.resize(job.bytes.len() + 8, 0);
    job.u8(b'r');
    let mut stage = stages.tool(Program::Driver)?;
    let [answer, ..] = stage.run(job.bytes, &mut |_| Vec::new())?;
    let answer = answer.ok_or("no answer")?;
    // One place, which is 0, then one report: its code and its severity.
    let mut r = Reader::new(&answer);
    assert_eq!([r.u32(), r.u32(), r.u32()], [1, 0, 1]);
    assert_eq!((r.str(), r.u8()), ("syntax-error", 0));
    Ok(r.str().to_owned())
}

#[test]
fn one_process_serves_every_text() {
    let stages = runner(module(), &folder("serves"));
    // Longer than a pipe holds.
    let long = "abc + ".repeat(50_000);
    for text in ["", "a + b", "x := 'é", &long] {
        assert_eq!(reported(&stages, text).as_deref(), Ok(text));
    }
    // A text on another thread has a process, which outlives the thread that
    // started it.
    std::thread::scope(|s| {
        for _ in 0..4 {
            // cost: four threads.
            s.spawn(|| assert_eq!(reported(&stages, "a").as_deref(), Ok("a")));
        }
    });
    let idle = lock(&stages.idle).len();
    assert!((1..=4).contains(&idle), "{idle} processes");
}

/// The stages of a build start and end on V8, where the driver's tests do not
/// run them with the feature `native`.
#[test]
fn a_builds_stages_run_on_node() {
    let dir = folder("build");
    let stages_dir = crate::StageDir::dev().unwrap();
    let programs = [Program::Front, Program::Opt, Program::Code];
    let modules = programs.map(|program| {
        let _ = stages_dir.read(program).unwrap();
        (program, stages_dir.path(program))
    });
    let modules: Vec<_> = modules.iter().map(|(p, path)| (*p, &**path)).collect();
    let stages = NodeStages::new(&modules, &dir, std::ffi::OsStr::new("node"), |_| ());
    for program in programs {
        // Its end is the answer to its first request for a job, and only a
        // process whose stage ended well waits for the next.
        drop(stages.tool(program).unwrap());
        assert_eq!(lock(&stages.idle).len(), 1, "{}", program.name());
    }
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

/// What a job's stage asks is answered, and its columns are kept.
#[test]
fn a_job_is_served_until_the_stage_asks_for_the_next() {
    let script = "read();
send(2, Buffer.from('next'));
const job = read();
send(2, Buffer.from('source'));
const answer = read();
send(1, Buffer.concat([Buffer.from([1, 0, 0, 0]), Buffer.from(job + '+' + answer)]));
send(2, Buffer.from('next'));
read();
send(3, Buffer.alloc(0));
while (read());";
    let mut stages = running("served", &format!("{FRAMES}{script}"));
    stages.modules = vec![(Program::Front, PathBuf::from("none.wasm"))];
    let mut front = stages.front().unwrap();
    let mut serve = |request: &[u8]| [b"<", request, b">"].concat();
    let columns = front.run(b"job".to_vec(), &mut serve).unwrap();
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
            let columns = front.run(job.into(), &mut |_| Vec::new()).unwrap();
            assert!(columns.iter().all(Option::is_none));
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
            let why = given(&stages, text).unwrap_err();
            assert!(why.starts_with("the `driver` stage on Node: "), "{why}");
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
        (
            "tag",
            "[2, 4, 0, 0, 0, 110, 101, 120, 116, 1, 5, 0, 0, 0, 99, 0, 0, 0, 7, 2, 4, 0, 0, 0, 110, 101, 120, 116, 3, 0, 0, 0, 0]",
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
        let why = given(&running(name, &script), "").unwrap_err();
        assert!(why.contains(says), "{name}: {why}");
    }
}

#[cfg(unix)]
#[test]
fn a_dropped_runner_leaves_no_process() {
    let stages = runner(module(), &folder("dropped"));
    reported(&stages, "a").unwrap();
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
    let process = stages.begin(Program::Driver).unwrap();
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
