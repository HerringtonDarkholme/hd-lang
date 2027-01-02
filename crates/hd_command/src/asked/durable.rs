//! Runs the guest of a durable run (`docs/compiler/durable-runs.md`) for the
//! commands in `selfhost/src/command/{run,resume}.hd`, which publish or open
//! the run and hold its engine: each of the guest's host calls goes to them
//! through the job's [`Talk`](super::talk::Talk).
//!
//! Cost: an ordinary run does none of it.

use hd_base::wire::Reader;
use hd_run::durable::Pipe;

use super::build::{Module, image, kept};
use super::run::{libraries, read_next};
use super::{flag, number, whole};
use crate::repl::Desk;

/// `durable`: runs the guest to its end, and gives its status
/// (`selfhost/src/command/durable_run.hd`).
pub(super) fn run(r: &mut Reader<'_>, desk: &Desk) -> Result<Vec<u8>, String> {
    let (setup, _) = (r.blob(), r.u8());
    let form = r.u8();
    let module = if form == 0 {
        kept().take(number(r))?
    } else if form == 2 {
        Module::native(image(r)?)
    } else {
        let linked = flag(r);
        let mut module = Module::wasm(r.blob().to_vec());
        module.linked = linked;
        module
    };
    let c = libraries(r);
    let start = r.str();
    let (resumed, replaying) = (flag(r), flag(r));
    whole(r)?;
    std::env::set_current_dir(start)
        .map_err(|e| format!("its working directory `{start}`: {e}"))?;
    let next = read_next(&mut Reader::new(setup), module, c)?;
    let mut pipe = Pipe::new(Box::new(desk.talk.stage()));
    pipe.set_replaying(replaying);
    Ok(vec![next.run_durable(&pipe.into_shared(), resumed)?])
}
