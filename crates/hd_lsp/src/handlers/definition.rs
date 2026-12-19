//! `textDocument/definition` (`cli.lsp.definition`): where the name at the
//! position is declared. A module's declaration is the start of its file.

use ls_types::{Location, Range, Uri};

use crate::analysis::Found;
use crate::text::{Encoding, Lines};

/// Where what an analysis found is declared; `uri_of` names a file's URI
/// by its project path and absolute path. `None` for a name with no
/// declaration in a file that has a path (a built-in).
#[must_use]
pub fn definition(
    found: &Found,
    encoding: Encoding,
    uri_of: &dyn Fn(&str, Option<&str>) -> Option<Uri>,
) -> Option<Location> {
    let (_, lo, hi) = found.reference.declaration?;
    let file = found.declared_in.as_ref()?;
    let lines = Lines::new(&file.text);
    Some(Location {
        uri: uri_of(&file.file, file.path.as_deref())?,
        range: Range {
            start: lines.at(lo as usize, encoding),
            end: lines.at(hi as usize, encoding),
        },
    })
}
