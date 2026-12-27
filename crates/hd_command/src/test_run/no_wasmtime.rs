//! The place of `wasmtime.rs` in a build without the `wasmtime` feature,
//! which refuses that engine when it reads its name.

use hd_base::wire::Reader;

/// No case ever runs.
pub(super) enum Run {}

impl Run {
    pub(super) fn read(_: &mut Reader<'_>) -> Result<Run, String> {
        Err(crate::engine::NO_WASMTIME.unwrap_or_default().to_owned())
    }

    pub(super) fn go(self, _: &super::Tell) -> Result<(), String> {
        match self {}
    }
}
