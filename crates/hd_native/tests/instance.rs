//! An instance's ends, in a build that holds the stage:
//! `cargo test -p hd_native --profile dist`.

use std::sync::{Arc, Mutex};

use hd_native::{Host, Instance};
use hd_stages::Program;

/// Answers `next` once with `job`, and every other request with nothing.
struct Once {
    job: Option<Vec<u8>>,
    held: Vec<u8>,
}

impl Host for Once {
    fn ask(&mut self, request: &[u8]) -> Result<Option<usize>, String> {
        self.held = match self.job.take() {
            Some(job) if request == b"next" => job,
            _ if request == b"next" => return Ok(None),
            _ => return Err("asked for a file".to_owned()),
        };
        Ok(Some(self.held.len()))
    }

    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        into.copy_from_slice(&self.held);
        Ok(())
    }

    fn give(&mut self, _: u32, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

fn new(host: Box<dyn Host>) -> Result<Instance, String> {
    let none = || "this build runs the module".to_owned();
    let expected = hd_native::hash(Program::Front).ok_or_else(none)?;
    Instance::new(Program::Front, expected, host).unwrap_or_else(|| Err(none()))
}

fn instance(job: Option<&[u8]>) -> Result<Instance, String> {
    let (job, held) = (job.map(<[u8]>::to_vec), Vec::new());
    new(Box::new(Once { job, held }))
}

#[test]
fn an_instance_waits_for_its_next_job_and_ends_on_an_empty_one() -> Result<(), String> {
    if !hd_native::BUILT {
        return Ok(());
    }
    // Dropped while it waits, it gives its memory back.
    for _ in 0..100 {
        let mut waiting = instance(None)?;
        assert!(waiting.resume()?);
        assert!(waiting.resume()?);
    }
    let mut ended = instance(Some(b""))?;
    assert!(!ended.resume()?);
    assert_eq!(
        ended.resume(),
        Err("the `front` stage has ended".to_owned())
    );
    Ok(())
}

#[test]
fn a_failed_instance_says_why() -> Result<(), String> {
    if !hd_native::BUILT {
        return Ok(());
    }
    let mut failed = instance(Some(b"no job of the front stage"))?;
    let why = failed.resume().err().unwrap_or_default();
    // The rest is the stage's own words.
    let said = "the `front` stage ended with status 101: explicit-panic: ";
    assert!(why.len() > said.len() && why.starts_with(said), "{why}");
    Ok(())
}

/// What an instance gave, each column after its tag.
type Columns = Vec<(u32, Vec<u8>)>;

/// A host that has the front stage parse `text`, and keeps what it gives.
struct Parses {
    jobs: Vec<Vec<u8>>,
    text: &'static str,
    held: Vec<u8>,
    given: Arc<Mutex<Columns>>,
}

impl Host for Parses {
    fn ask(&mut self, request: &[u8]) -> Result<Option<usize>, String> {
        self.held = if request == b"next" {
            let Some(job) = self.jobs.pop() else {
                return Ok(None);
            };
            job
        } else {
            // `source`: the text, which no other instance wants the parse of.
            [self.text.as_bytes(), &[0]].concat()
        };
        Ok(Some(self.held.len()))
    }

    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        into.copy_from_slice(&self.held);
        Ok(())
    }

    fn give(&mut self, tag: u32, column: &[u8]) -> Result<(), String> {
        let mut given = self.given.lock().map_err(|why| why.to_string())?;
        given.push((tag, column.to_vec()));
        Ok(())
    }
}

/// The columns of a small module's parse, from an instance of its own.
fn parsed() -> Result<Columns, String> {
    let text = "## Adds one.\npub fn next(x: i32) -> i32:\n    x + 1\n";
    let key = format!("syntax {:032x}", hd_base::hash128(text.as_bytes()).0);
    let given = Arc::default();
    let host = Parses {
        jobs: vec![key.into_bytes()],
        text,
        held: Vec::new(),
        given: Arc::clone(&given),
    };
    // It waits for the next job once it did this one.
    if !new(Box::new(host))?.resume()? {
        return Err("it ended".to_owned());
    }
    let given = given.lock().map_err(|why| why.to_string())?;
    Ok(given.clone())
}

/// An instance gets the memory of one that ended, with what that one wrote in
/// it, and does with it what it does with new memory.
#[test]
fn an_instance_does_the_same_in_memory_that_another_filled() -> Result<(), String> {
    if !hd_native::BUILT {
        return Ok(());
    }
    let first = parsed()?;
    assert!(!first.is_empty(), "the stage gave no column");
    for (round, byte) in [0xFF, 0x01, 0x80, 0xFF].into_iter().enumerate() {
        // No job, so it fails, after it read these bytes into its heap. The
        // other tests' instances take from the same memories, so each round
        // leaves more than one filled.
        let mut filled = [const { None }; 4];
        for one in &mut filled {
            let one = one.insert(instance(Some(&vec![byte; 9 << 20]))?);
            assert!(one.resume().is_err());
        }
        filled.fill_with(|| None);
        assert_eq!(parsed()?, first, "round {round}");
    }
    Ok(())
}

/// A host whose answer to the first question does to the instance what a bug
/// of the stage's code would.
struct Harms(&'static str);

/// Fills the stack that it runs on, which is the instance's.
fn deeper(depth: usize) -> usize {
    let frame = std::hint::black_box([depth; 64]);
    if frame[0] == usize::MAX {
        return 0;
    }
    deeper(depth + 1) + frame[depth % 64]
}

impl Host for Harms {
    fn ask(&mut self, request: &[u8]) -> Result<Option<usize>, String> {
        match self.0 {
            // Past the heap that it has, and inside what is set aside for it.
            "memory" => {
                let outside = request.as_ptr().wrapping_add(5 << 30);
                // SAFETY: nothing is there, and the read ends the process.
                #[allow(unsafe_code)]
                let read = unsafe { outside.read_volatile() };
                Ok(Some(usize::from(read)))
            }
            _ => Ok(Some(deeper(0))),
        }
    }

    fn answer(&mut self, _: &mut [u8]) -> Result<(), String> {
        Ok(())
    }

    fn give(&mut self, _: u32, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

/// The variable that names the harm in a process of its own.
const HARM: &str = "HD_NATIVE_TEST_HARM";

#[test]
fn a_mismatched_stage_hash_falls_back_to_files() {
    if !hd_native::BUILT {
        return;
    }
    let built = hd_native::hash(Program::Front).expect("built front hash");
    let other = hd_base::Hash128(built.0 ^ 1);
    assert!(hd_native::holds(Program::Front, built));
    assert!(!hd_native::holds(Program::Front, other));
    let host = Box::new(Once {
        job: None,
        held: Vec::new(),
    });
    assert!(Instance::new(Program::Front, other, host).is_none());
}

#[test]
fn a_fault_of_the_stage_is_an_internal_error_that_names_it() -> std::io::Result<()> {
    let name = "a_fault_of_the_stage_is_an_internal_error_that_names_it";
    if !hd_native::BUILT {
        return Ok(());
    }
    if let Ok(harm) = std::env::var(HARM) {
        let harm = if harm == "memory" { "memory" } else { "stack" };
        let ran = new(Box::new(Harms(harm))).and_then(|mut i| i.resume());
        panic!("it went on: {ran:?}");
    }
    for (harm, why) in [
        ("memory", "it used memory that it does not have"),
        ("stack", "its stack is full"),
    ] {
        let output = std::process::Command::new(std::env::current_exe()?)
            .args([name, "--exact", "--nocapture"])
            .env(HARM, harm)
            .output()?;
        let error = String::from_utf8_lossy(&output.stderr);
        let line =
            format!("error: the compiler hit a bug in stage front ({why}); please report it\n");
        assert!(error.ends_with(&line), "{harm}: {error}");
        assert_eq!(output.status.code(), Some(101), "{harm}: {error}");
    }
    Ok(())
}
