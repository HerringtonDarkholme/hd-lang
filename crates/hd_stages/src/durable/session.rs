//! The REPL session journal bridge over the `durable` stage
//! (`selfhost/src/durable/session.hd`, jobs 19–30).

use std::sync::{Arc, Mutex};

use hd_run::journal::{SharedStage, Stage};

use crate::Front;
use crate::host_abi::answer;

type Start = Box<dyn FnOnce() -> Result<Box<dyn Front>, String> + Send>;

enum SessionStage {
    Lazy(Option<Start>),
    Live(Box<dyn Front>),
}

fn no_machine(_: &[u8]) -> Vec<u8> {
    [&[1u8][..], b"a session journal job uses no host machine"].concat()
}

impl Stage for SessionStage {
    fn ask(&mut self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        if let SessionStage::Lazy(start) = self {
            let start = start
                .take()
                .ok_or_else(|| "the `durable` stage already failed to start".to_owned())?;
            *self = SessionStage::Live(start()?);
        }
        let SessionStage::Live(stage) = self else {
            unreachable!("initialized above")
        };
        answer(&mut **stage, job, &mut no_machine)
    }
}

/// Wraps an already-started `durable` stage as a REPL session [`SharedStage`].
#[must_use]
pub fn backend(stage: Box<dyn Front>) -> SharedStage {
    Arc::new(Mutex::new(SessionStage::Live(stage)))
}

/// Starts the `durable` stage lazily on the first session journal job so
/// opening a REPL session pays nothing before the first input.
#[must_use]
pub fn lazy(
    start: impl FnOnce() -> Result<Box<dyn Front>, String> + Send + 'static,
) -> SharedStage {
    Arc::new(Mutex::new(SessionStage::Lazy(Some(Box::new(start)))))
}
