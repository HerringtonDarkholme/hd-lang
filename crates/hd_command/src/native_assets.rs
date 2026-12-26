//! The C libraries of a program's packages (`cli.host.c.asset.*`), which the
//! package stage finds (`selfhost/src/deps/assets.hd`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use hd_deps::{Remote, Wanted};

use crate::node::Refusal;

/// The lines of `hd.sum` that pin libraries.
pub(crate) type Pins = BTreeMap<String, String>;

/// The file of each library of `wanted`, which `pins` pins unless its
/// package commits it. Nothing is fetched.
pub(crate) fn libraries(wanted: &[Wanted<'_>], pins: &Pins) -> Result<Vec<PathBuf>, Refusal> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    Remote::new(crate::cache_root())
        .libraries(wanted, pins)?
        .into_iter()
        .map(|found| found.map_err(|why| Refusal::new(why.code, why.message)))
        .collect()
}
