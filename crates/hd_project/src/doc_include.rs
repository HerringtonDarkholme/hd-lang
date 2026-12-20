//! Documentation includes (`cli.doc.include.*`): a `##` line whose whole
//! text is `@include("PATH")` stands for the lines of the file at PATH.
//! Recognition, the path rule and the one-level expansion live here, so a
//! package's readers, std's readers and the std build expand one way.
//! Reading is the caller's: a package reads its directory, std its manifest
//! (`cli.doc.include.std`).

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use hd_syntax::{CommentKind, Lexed};

/// The literal path of a whole documentation-comment include line.
#[must_use]
pub fn doc_include_path(comment: &str) -> Option<&str> {
    let text = comment.strip_prefix("##")?;
    doc_include_text_path(text.strip_prefix(' ').unwrap_or(text))
}

/// The same include form after documentation markers have been removed.
#[must_use]
pub fn doc_include_text_path(text: &str) -> Option<&str> {
    let text = text.trim_end_matches('\r');
    text.strip_prefix("@include(\"")?.strip_suffix("\")")
}

/// One include line: a documentation comment that is its line's only text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocInclude<'a> {
    /// PATH as written.
    pub path: &'a str,
    /// The 0-based line.
    pub line: usize,
    /// Byte offsets of the line's start and of the comment's start and end.
    pub start: usize,
    pub lo: usize,
    pub hi: usize,
}

/// The include line that comment `i` of `lexed` is, if it is one.
/// cost: O(1) plus the comment's and its indentation's bytes.
#[must_use]
pub fn doc_include_at<'a>(text: &'a str, lexed: &Lexed, i: usize) -> Option<DocInclude<'a>> {
    let toks = &lexed.tokens;
    if !matches!(
        toks.com_kind.get(i)?,
        CommentKind::Doc | CommentKind::ModuleDoc
    ) {
        return None;
    }
    let lo = toks.com_start[i] as usize;
    let hi = toks.com_end[i] as usize;
    let path = doc_include_path(text.get(lo..hi)?)?;
    let line = toks.line_of(toks.com_start[i]);
    let start = *toks.line_start.get(line)? as usize;
    text.get(start..lo)?
        .chars()
        .all(char::is_whitespace)
        .then_some(DocInclude {
            path,
            line,
            start,
            lo,
            hi,
        })
}

/// Every include line of `text`, in order. cost: one pass over the comments.
pub fn doc_includes<'a, 'l>(
    text: &'a str,
    lexed: &'l Lexed,
) -> impl Iterator<Item = DocInclude<'a>> + use<'a, 'l> {
    (0..lexed.tokens.com_kind.len()).filter_map(move |i| doc_include_at(text, lexed, i))
}

/// PATH below its root, with `.` parts dropped and each inner `..` folded
/// (`cli.doc.include.path`). An absolute PATH, or one that climbs above the
/// root, is an error naming `root`, as "package" or "std".
/// cost: one pass over PATH's components.
pub fn doc_include_relative(path: &str, root: &str) -> Result<PathBuf, String> {
    let relative = Path::new(path);
    if relative.is_absolute() {
        return Err(format!(
            "the include path must be relative to the {root} root"
        ));
    }
    let mut clean = PathBuf::new();
    for part in relative.components() {
        match part {
            Component::Normal(p) => clean.push(p),
            Component::CurDir => {}
            Component::ParentDir if clean.pop() => {}
            _ => return Err(format!("the include path leaves the {root} root")),
        }
    }
    Ok(clean)
}

/// Where one line of an expanded text comes from.
#[derive(Clone, Debug)]
pub struct DocLine {
    /// The source, or the included file as its reader names it.
    pub file: Arc<str>,
    /// The 1-based line in `file`.
    pub line: u32,
    /// Whether the line is the source's own, not an included file's.
    pub comment: bool,
}

/// A source with its include lines expanded.
#[derive(Clone, Debug, Default)]
pub struct DocExpansion {
    pub text: String,
    /// Expanded line -> original file and line.
    pub lines: Vec<DocLine>,
    /// Each include line's PATH as written, in order.
    pub includes: Vec<String>,
}

/// `text`, the source `file`, with each include line replaced by the lines
/// of its file as `##` lines at the line's indentation. Only the source's
/// own comments are visited, so an included file's include lines stay text
/// (`cli.doc.include.nested`) and expansion never recurses. `read` gets
/// each PATH as written and gives the name of the file it read and its
/// text; its error stops the expansion at that line.
/// cost: one lexing of `text`, one `read` per include line, and the
/// output's bytes.
pub fn expand_doc_includes<'t, E>(
    file: &str,
    text: &'t str,
    mut read: impl FnMut(&str) -> Result<(Arc<str>, Arc<str>), E>,
) -> Result<DocExpansion, (DocInclude<'t>, E)> {
    let lexed = hd_syntax::lex(text.as_bytes());
    let mut found = Vec::new();
    for include in doc_includes(text, &lexed) {
        match read(include.path) {
            Ok(content) => found.push((include, content)),
            Err(error) => return Err((include, error)),
        }
    }
    let mut out = DocExpansion {
        includes: found.iter().map(|(i, _)| i.path.to_owned()).collect(),
        ..DocExpansion::default()
    };
    let source: Arc<str> = Arc::from(file);
    // Include lines come in line order, one at most per line.
    let mut next = found.iter().peekable();
    for (line, original) in text.lines().enumerate() {
        if let Some((include, (name, content))) = next.next_if(|(i, _)| i.line == line) {
            let indent = &text[include.start..include.lo];
            for (index, included) in content
                .lines()
                .chain(content.is_empty().then_some(""))
                .enumerate()
            {
                out.text.push_str(indent);
                out.text.push_str("## ");
                out.text.push_str(included);
                out.text.push('\n');
                out.lines.push(DocLine {
                    file: Arc::clone(name),
                    line: u32::try_from(index + 1).unwrap_or(u32::MAX),
                    comment: false,
                });
            }
        } else {
            out.text.push_str(original);
            out.text.push('\n');
            out.lines.push(DocLine {
                file: Arc::clone(&source),
                line: u32::try_from(line + 1).unwrap_or(u32::MAX),
                comment: true,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_include_is_a_whole_documentation_line() {
        let text = include_str!("doc_include_lines.hd");
        let lexed = hd_syntax::lex(text.as_bytes());
        let found: Vec<_> = doc_includes(text, &lexed)
            .map(|i| (i.path, i.line))
            .collect();
        assert_eq!(found, [("a.md", 0), ("d.md", 4)]);
    }

    #[test]
    fn paths_fold_inside_their_root_and_never_leave_it() {
        assert_eq!(
            doc_include_relative("./a/../b/c.md", "std"),
            Ok(PathBuf::from("b/c.md"))
        );
        for escaping in ["../a.md", "a/../../b.md", "/abs.md"] {
            assert!(
                doc_include_relative(escaping, "std").is_err_and(|e| e.contains("std root")),
                "{escaping}"
            );
        }
    }

    #[test]
    fn expansion_keeps_indentation_origins_and_nested_directives() -> Result<(), String> {
        let text = include_str!("doc_include_nested.hd");
        let expanded = expand_doc_includes("src/lib.hd", text, |path| {
            Ok::<_, String>((
                Arc::from(format!("/root/{path}").as_str()),
                Arc::from("One.\n@include(\"deeper.md\")\n"),
            ))
        })
        .map_err(|(_, e)| e)?;
        assert_eq!(
            expanded.text,
            include_str!("doc_include_nested.expanded.hd")
        );
        let origins: Vec<_> = expanded
            .lines
            .iter()
            .map(|l| (&*l.file, l.line, l.comment))
            .collect();
        assert_eq!(
            origins,
            [
                ("src/lib.hd", 1, true),
                ("src/lib.hd", 2, true),
                ("/root/g.md", 1, false),
                ("/root/g.md", 2, false),
                ("src/lib.hd", 4, true),
            ]
        );
        assert_eq!(expanded.includes, ["g.md"]);
        let failed = expand_doc_includes("src/lib.hd", text, |_| Err("gone"));
        assert!(failed.is_err_and(|(at, e)| at.line == 2 && at.path == "g.md" && e == "gone"));
        Ok(())
    }
}
