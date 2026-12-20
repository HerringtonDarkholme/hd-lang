//! `textDocument/references` (`cli.lsp.references`): every place the
//! package names what the name at the position refers to.

use ls_types::{Location, Range, Uri};

use crate::analysis::Uses;
use crate::text::{Encoding, Lines};

/// The locations of `uses`, in its file and offset order, without the
/// declaration unless `include_declaration`; `uri_of` names a file's URI
/// by its project path and absolute path, and a file it names none for is
/// left out.
///
/// Cost: one line index per file, built when its first place is shown.
#[must_use]
pub fn references(
    uses: &Uses,
    include_declaration: bool,
    encoding: Encoding,
    uri_of: &dyn Fn(&str, Option<&str>) -> Option<Uri>,
) -> Vec<Location> {
    let mut out = Vec::new();
    let mut shown: Option<(&str, Option<Uri>, Lines<'_>)> = None;
    for place in &uses.places {
        if place.declaration && !include_declaration {
            continue;
        }
        let file = &place.file;
        if shown.as_ref().is_none_or(|(f, _, _)| *f != file.file) {
            shown = Some((
                &file.file,
                uri_of(&file.file, file.path.as_deref()),
                Lines::new(&file.text),
            ));
        }
        let Some((_, Some(uri), lines)) = &shown else {
            continue;
        };
        let (lo, hi) = place.span;
        out.push(Location {
            uri: uri.clone(),
            range: Range {
                start: lines.at(lo as usize, encoding),
                end: lines.at(hi as usize, encoding),
            },
        });
    }
    out
}
