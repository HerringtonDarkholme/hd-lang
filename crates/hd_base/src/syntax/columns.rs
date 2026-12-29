//! What the front stage gives of a file (`selfhost/src/syntax/columns.hd`):
//! its token and tree columns, each a list of numbers, what the lexer and the
//! parser report, and its skim (`selfhost/src/syntax/file_skim.hd`), all in one
//! list of bytes. Their order is in
//! `docs/compiler/syntax.md` §4.7.
//!
//! A build reads only the diagnostics ([`File`]): the other columns are bytes
//! that it hands to another instance of the stage.

use crate::NodeIdx;
use crate::diag::DiagBuf;
use crate::wire::Reader;

/// How many columns a file has.
const COLUMNS: usize = 20;

/// The places of the columns that Rust reads.
const TOKEN_START: usize = 1;
const TOKEN_END: usize = 2;
const NODE_FIRST: usize = 13;
const NODE_LAST: usize = 14;
const DIAGNOSTICS: usize = 16;
const SKIM: usize = 19;

/// Columns that do not make a file: a stage bug, never a user error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnError(pub String);

impl std::fmt::Display for ColumnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a build keeps of a file's syntax.
#[derive(Clone, Debug)]
pub struct File {
    columns: Vec<u8>,
    /// What the lexer and the parser report, as in the file 0.
    pub diagnostics: DiagBuf,
}

impl File {
    /// The file of a text of `len` bytes, whose every column is in `columns`,
    /// each after its length in bytes (`file_columns` of
    /// `selfhost/src/syntax/columns.hd`).
    ///
    /// # Errors
    /// A missing column, and diagnostics that do not read.
    pub fn of(len: u32, columns: Vec<u8>) -> Result<File, ColumnError> {
        crate::work::add(crate::work::Counter::LexedBytes, u64::from(len));
        let all = split(&columns)
            .ok_or_else(|| ColumnError(format!("a file's columns that are not {COLUMNS}")))?;
        let mut rows = Reader::new(all[DIAGNOSTICS]);
        let diagnostics = DiagBuf::read(&mut rows);
        if !rows.ok() || !rows.at_end() {
            return Err(ColumnError("a file's diagnostics do not read".to_owned()));
        }
        Ok(File {
            columns,
            diagnostics,
        })
    }

    /// What the text says before its uses are resolved.
    #[must_use]
    pub fn skim(&self) -> &[u8] {
        split(&self.columns).map_or(&[], |all| all[SKIM])
    }

    /// Adds the file, whose text is `source`, for an instance of the front
    /// stage that did not parse it (`read_file` of
    /// `selfhost/src/syntax/columns.hd`). cost: one copy.
    pub fn write(&self, source: &str, out: &mut Vec<u8>) {
        out.reserve(5 + source.len() + self.columns.len());
        out.extend_from_slice(&to_u32(source.len()).to_le_bytes());
        out.extend_from_slice(source.as_bytes());
        out.extend_from_slice(&self.columns);
    }

    /// The bytes of the text from the first token of `node` to its last;
    /// `None` for a node that holds none, or that the tree does not have.
    /// cost: O(1).
    #[must_use]
    pub fn node(&self, node: NodeIdx) -> Option<(u32, u32)> {
        let all = split(&self.columns)?;
        let at = |column: usize, k: u32| {
            let words = all[column].as_chunks::<4>().0;
            words.get(k as usize).map(|word| u32::from_le_bytes(*word))
        };
        Some((
            at(TOKEN_START, at(NODE_FIRST, node.raw())?)?,
            at(TOKEN_END, at(NODE_LAST, node.raw())?)?,
        ))
    }
}

/// The columns that `columns` holds.
fn split(columns: &[u8]) -> Option<[&[u8]; COLUMNS]> {
    let mut r = Reader::new(columns);
    let all = std::array::from_fn(|_| r.blob());
    (r.ok() && r.at_end()).then_some(all)
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, File, NODE_FIRST, NODE_LAST, TOKEN_END, TOKEN_START};
    use crate::NodeIdx;
    use crate::wire::Writer;

    #[test]
    fn bytes_that_are_no_files_columns_are_refused_and_nodes_read_token_spans() {
        let refused = |columns: Vec<u8>, why: &str| {
            let error = File::of(3, columns).unwrap_err();
            assert!(error.0.contains(why), "{error} lacks {why}");
        };
        refused(Vec::new(), "not 20");
        refused(vec![0; 4 * 21], "not 20");
        refused(vec![0; 4 * 20], "diagnostics do not read");

        let mut w = Writer::default();
        for col in 0..COLUMNS {
            let words: &[u32] = match col {
                TOKEN_START => &[0, 7],
                TOKEN_END => &[6, 16],
                NODE_FIRST => &[0, 0],
                NODE_LAST => &[1, 0],
                16 => &[0], // zero diagnostics
                _ => &[],
            };
            let bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
            w.blob(&bytes);
        }
        let file = File::of(16, w.bytes).expect("valid columns");
        assert!(file.diagnostics.is_empty());
        assert_eq!(file.node(NodeIdx::from_raw(0)), Some((0, 16)));
        assert_eq!(file.node(NodeIdx::from_raw(1)), Some((0, 6)));
        assert_eq!(file.node(NodeIdx::from_raw(1000)), None);
    }
}
