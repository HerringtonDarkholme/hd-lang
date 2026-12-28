//! The place of an engine that this build lacks, whose name is refused when it is
//! read.

use std::sync::Arc;

use hd_base::wire::Reader;

/// No case ever runs.
pub(super) enum Run {}

impl Run {
    pub(super) fn read(
        _: Arc<crate::test_cmd::Package>,
        _: &mut Reader<'_>,
    ) -> Result<Run, String> {
        Err("this build of hd lacks that engine".to_owned())
    }

    pub(super) fn go(self, _: &super::Tell) -> Result<(), String> {
        match self {}
    }
}
