//! The runs of the driver that hd asks for in the compiler's own tests
//! (`selfhost/src/cases/builds.hd`): their sources, the store that they share,
//! the blobs that they leave, and the engines that run their modules.

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hd_driver::WasmTarget;
use hd_driver::command::{CommandRun, StdPackage};
use hd_driver::host::RawDriverOut;
use hd_project::{MemorySources, SourceSet};
use serde::{Deserialize, Serialize};

use super::{Native, node_host};
use crate::runner::{self, Answer};

/// The store every run of the process shares, so that std is prepared once per
/// build setting. Each run is a [run](crate::SingleFlight::run) of it.
pub(super) fn shared_store() -> &'static crate::SuiteStore {
    static STORE: OnceLock<crate::SuiteStore> = OnceLock::new();
    STORE.get_or_init(crate::suite_store)
}

/// What hd asks beside files (`Ask` of `selfhost/src/bin/cases_stage.hd`).
#[derive(Deserialize)]
enum Ask {
    Drive {
        on: Drive,
    },
    Blob {
        run: usize,
        blob: u32,
    },
    Printed {
        run: usize,
        blob: u32,
        end: usize,
    },
    StdText {
        path: String,
    },
    Looked {
        run: usize,
        kind: String,
    },
    Execute {
        run: usize,
        blob: u32,
        native: bool,
        chosen: Option<String>,
    },
}

/// What a run is over (`Drive` of `selfhost/src/cases/builds.hd`).
#[derive(Deserialize)]
struct Drive {
    std: Vec<(String, String)>,
    leaf: Option<String>,
    sets: Vec<Vec<(String, String)>>,
    wasm64: bool,
    deltas: Vec<(usize, u32)>,
}

/// What a program did (`Ran` of `selfhost/src/cases/build.hd`).
#[derive(Serialize)]
enum Ran {
    Ended {
        exit: u8,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    Overran,
    Failed {
        why: String,
    },
}

/// How long a program may run on the shared host. One of a stage case runs in
/// milliseconds; one that overruns fails alone.
const LIMIT: Duration = Duration::from_mins(1);

/// The runs of one job, by their number.
#[derive(Default)]
pub(super) struct Drives(Vec<RawDriverOut>);

impl Drives {
    /// The answer to `request`: a file below `tests`, or about a run. One that
    /// panics fails its job, and the others go on.
    pub(super) fn serve(&mut self, tests: &Path, native: Native, request: &[u8]) -> Vec<u8> {
        runner::serve(tests, request, &mut |ask, rest| {
            runner::caught(|| self.answer(native, ask, rest))?
        })
    }

    fn answer(&mut self, native: Native, ask: Ask, rest: &[u8]) -> Answer {
        Ok(Some(match ask {
            Ask::Drive { on } => {
                let out = self.drive(&on, rest)?;
                let run = u32::try_from(self.0.len()).expect("few runs");
                let answer = [&run.to_le_bytes(), &out.reply[..]].concat();
                self.0.push(out);
                answer
            }
            Ask::Blob { run, blob } => self.blob(run, blob)?.to_vec(),
            Ask::Printed { run, blob, end } => {
                let wasm = self.blob(run, blob)?;
                json(&printed(wasm.get(..end).ok_or("the module is shorter")?)?)
            }
            Ask::StdText { path } => {
                let text = crate::std_library().text(&path);
                text.ok_or_else(|| format!("no std module `{path}`"))?
                    .as_bytes()
                    .to_vec()
            }
            Ask::Looked { run, kind } => {
                let counters = &self.0.get(run).ok_or("no such run")?.counters;
                json(&(counters.hit(&kind), counters.miss(&kind)))
            }
            Ask::Execute {
                run,
                blob,
                native: on_native,
                chosen,
            } => {
                let wasm = self.blob(run, blob)?;
                let ran = match chosen.as_deref() {
                    // Its functions may be in the form that only hd's own engine
                    // reads (`pkg.emit.direct`).
                    chosen if on_native => native(&wasm, chosen),
                    Some(tests) => node_host::run_tests(&wasm, tests, LIMIT),
                    None => node_host::run(&wasm, &[], LIMIT),
                };
                json(&match ran {
                    Ok(ran) => Ran::Ended {
                        exit: ran.exit,
                        stdout: ran.stdout,
                        stderr: ran.stderr,
                    },
                    Err(why) if why.starts_with(node_host::TIMED_OUT) => Ran::Overran,
                    Err(why) => Ran::Failed { why },
                })
            }
        }))
    }

    /// The blob `blob` that the run `run` left.
    pub(super) fn blob(&self, run: usize, blob: u32) -> Result<Arc<[u8]>, String> {
        self.0.get(run).ok_or("no such run")?.blobs.read_arc(blob)
    }

    /// One run for the request `job`. With modules of std of its own, std is its
    /// root.
    ///
    /// cost: with those, one listing of std.
    fn drive(&self, on: &Drive, job: &[u8]) -> Result<RawDriverOut, String> {
        static STD: OnceLock<StdPackage> = OnceLock::new();
        let library = crate::std_library();
        let shared = STD.get_or_init(|| StdPackage::new(library, library.hash));
        let edited = crate::std_with(on.std.iter().map(|(path, text)| (&path[..], &text[..])));
        let own = (!on.std.is_empty()).then(|| {
            let hash = hd_driver::sources_hash(&edited, on.leaf.as_deref());
            StdPackage::new(&edited, hash)
        });
        let roots: Vec<MemorySources> = on.sets.iter().map(|files| sources(files)).collect();
        let mut sets: Vec<&dyn SourceSet> = roots.iter().map(|set| set as _).collect();
        let mut listed: Vec<_> = roots.iter().map(SourceSet::list).collect();
        let std = own.as_ref().unwrap_or(shared);
        listed.push(std.listed.clone());
        sets.push(if own.is_some() { &edited } else { library });
        let deltas = (on.deltas.iter()).map(|(run, blob)| self.blob(*run, *blob));
        let store = shared_store().run();
        let run = CommandRun {
            std,
            sets,
            listed,
            target: if on.wasm64 {
                WasmTarget::Wasm64
            } else {
                WasmTarget::Wasm32
            },
            deltas: &deltas.collect::<Result<Vec<_>, _>>()?,
            positions: false,
            job,
        };
        Ok(run.go(&crate::serial_host(&MemorySources::default(), &store)))
    }
}

fn sources(files: &[(String, String)]) -> MemorySources {
    let mut sources = MemorySources::default();
    for (path, text) in files {
        sources.insert(path, text);
    }
    sources
}

/// The lines that `wasm` prints as, each with the byte it starts at.
fn printed(wasm: &[u8]) -> Result<Vec<(u64, String)>, String> {
    let mut storage = String::new();
    let lines = wasmprinter::Config::new()
        .offsets_and_lines(wasm, &mut storage)
        .map_err(|e| e.to_string())?;
    Ok(lines
        .filter_map(|(at, line)| Some((at?, line.trim().to_owned())))
        .collect())
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("text and numbers are JSON")
}
