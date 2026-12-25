//! What every runner of a stage does with the columns it gives: Node's over
//! pipes ([`crate::node`]), and `hd_command`'s in process on Wasmtime.

use crate::Given;
use hd_syntax::columns::{Column, Tag};

/// The column numbered `n`.
///
/// # Errors
/// No column has that number.
pub fn column_tag(n: u32) -> Result<Tag, String> {
    Tag::of(n).ok_or_else(|| format!("the stage gave column tag {n}, which is no column"))
}

/// Puts column `tag` of a job where its columns go. cost: one copy.
///
/// # Errors
/// The job has no such column, or it was given.
pub fn put(given: &mut Given, tag: u32, column: Column<'_>) -> Result<(), String> {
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
pub fn copied(bytes: usize) {
    hd_base::work::add(hd_base::work::Counter::StageCopies, 1);
    hd_base::work::add(hd_base::work::Counter::StageCopiedBytes, bytes as u64);
}

/// Puts column `tag`, `bytes` of elements of `width` bytes each, little-endian,
/// where the job's go, unless one was refused before it.
// cost: one copy, and one more of a column of wider elements.
pub fn take(given: &mut Result<Given, String>, tag: u32, width: u8, bytes: &[u8]) {
    let Ok(columns) = given else {
        return;
    };
    let whole = |rest: &[u8]| {
        rest.is_empty()
            .then_some(())
            .ok_or_else(|| format!("the stage gave part of an element in column {tag}"))
    };
    let taken = match width {
        1 => put(columns, tag, Column::Bytes(bytes)),
        2 => {
            let (halves, rest) = bytes.as_chunks::<2>();
            let halves: Vec<u16> = halves.iter().map(|b| u16::from_le_bytes(*b)).collect();
            whole(rest).and_then(|()| put(columns, tag, Column::Halves(&halves)))
        }
        4 => {
            let (words, rest) = bytes.as_chunks::<4>();
            let words: Vec<u32> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
            whole(rest).and_then(|()| put(columns, tag, Column::Words(&words)))
        }
        _ => Err(format!("the stage gave column {tag} of width {width}")),
    };
    if let Err(why) = taken {
        *given = Err(why);
    }
}
