//! What every runner of a stage does with the columns it gives: Node's over
//! pipes ([`crate::node`]), and `hd_command`'s in process on `hd_engine`.

use crate::UnitColumns;

/// Puts column `tag` of a job, `bytes`, in `given`, unless one was refused
/// before it, which is why the job failed. cost: one copy.
pub fn put(given: &mut Result<UnitColumns, String>, tag: u32, bytes: &[u8]) {
    let Ok(columns) = given else {
        return;
    };
    let slot = (tag as usize)
        .checked_sub(1)
        .and_then(|k| columns.get_mut(k));
    let Some(slot) = slot else {
        *given = Err(format!(
            "the stage gave column tag {tag}, which is no column of a job"
        ));
        return;
    };
    *slot = Some(bytes.to_vec());
    copied(bytes.len());
}

/// Counts one copy of `bytes` between a stage and the compiler.
pub fn copied(bytes: usize) {
    hd_base::work::add(hd_base::work::Counter::StageCopies, 1);
    hd_base::work::add(hd_base::work::Counter::StageCopiedBytes, bytes as u64);
}
