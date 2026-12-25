//! What both runners of a stage do with what it gives: Wasmtime's in
//! process (`engine/wasmtime/stage.rs`) and Node's over pipes
//! (`node_stage.rs`).

use hd_driver::selfhost::Given;
use hd_syntax::columns::{Column, Tag};

/// The column numbered `n`, or why there is none.
pub(crate) fn column_tag(n: u32) -> Result<Tag, String> {
    Tag::of(n).ok_or_else(|| format!("the stage gave column tag {n}, which is no column"))
}

/// Puts column `tag` of a job where its columns go. cost: one copy.
pub(crate) fn put(given: &mut Given, tag: u32, column: Column<'_>) -> Result<(), String> {
    match given {
        Given::Syntax(columns) => columns.put(column_tag(tag)?, column).map_err(|e| e.0)?,
        Given::Unit(columns) => {
            let slot = (tag as usize)
                .checked_sub(1)
                .and_then(|k| columns.get_mut(k));
            let (Some(slot), Column::Bytes(bytes)) = (slot, column) else {
                return Err(format!(
                    "the stage gave column tag {tag}, which is no column of a unit"
                ));
            };
            *slot = Some(bytes.to_vec());
        }
    }
    copied(column.bytes());
    Ok(())
}

/// Counts one copy of `bytes` between a stage and the compiler.
pub(crate) fn copied(bytes: usize) {
    hd_base::work::add(hd_base::work::Counter::StageCopies, 1);
    hd_base::work::add(hd_base::work::Counter::StageCopiedBytes, bytes as u64);
}
