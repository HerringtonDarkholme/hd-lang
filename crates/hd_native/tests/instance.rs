//! An instance's ends, in a build that holds the stage (`--release`).

use hd_native::{Host, Instance};
use hd_syntax::columns::Column;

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

    fn give(&mut self, _: u32, _: Column<'_>) -> Result<(), String> {
        Ok(())
    }
}

fn instance(job: Option<&[u8]>) -> Result<Instance, String> {
    let (job, held) = (job.map(<[u8]>::to_vec), Vec::new());
    Instance::new(Box::new(Once { job, held }))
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
    assert_eq!(ended.resume(), Err("the front stage has ended".to_owned()));
    Ok(())
}

#[test]
fn a_failed_instance_says_why() -> Result<(), String> {
    if !hd_native::BUILT {
        return Ok(());
    }
    let mut failed = instance(Some(b"no job of the front stage"))?;
    let why = failed.resume().err().unwrap_or_default();
    assert_eq!(
        why,
        "the `front` stage ended with status 101: explicit-panic: expected a goal, \
         found 'no job of the front stage'"
    );
    Ok(())
}
