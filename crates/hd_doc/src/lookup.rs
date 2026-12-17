//! `hd doc NAME` (`cli.doc.name`): one item, one module, or one standard
//! library entry, as Markdown.

use super::Links;
use super::exports::Exports;
use super::{Module, Package, impls, module_page, module_path, shown_name, stdref};
use hd_base::SliceSort as _;

/// The most suggestions a missing NAME gets.
const SUGGESTIONS: usize = 8;

/// The names of `names` to suggest for `wanted`: those that hold its last
/// segment first, then the rest, at most [`SUGGESTIONS`].
pub(crate) fn rank(mut names: Vec<String>, wanted: &str) -> Vec<String> {
    let last = wanted.rsplit('.').next().unwrap_or(wanted).to_lowercase();
    names.sort_stable();
    names.dedup();
    let (mut close, rest): (Vec<String>, Vec<String>) = names
        .into_iter()
        .partition(|n| !last.is_empty() && n.to_lowercase().contains(&last));
    close.extend(rest);
    close.truncate(SUGGESTIONS);
    close
}

/// The headings of a Markdown page outside code blocks: (level, text in
/// code, line index).
pub(crate) fn headings(md: &str) -> Vec<(usize, String, usize)> {
    let mut out = Vec::new();
    let mut fenced = false;
    for (i, line) in md.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && line.starts_with('#') {
            let level = line.bytes().take_while(|b| *b == b'#').count();
            let text = line[level..].trim();
            let text = text.strip_prefix("Module ").unwrap_or(text);
            if !text.starts_with('`') {
                continue;
            }
            out.push((level, text.trim_matches('`').to_owned(), i));
        }
    }
    out
}

/// The section of `heading`: from its line to the next heading of the same
/// or a higher level (`cli.doc.name`).
fn section(md: &str, heading: usize) -> String {
    let lines: Vec<&str> = md.lines().collect();
    let all = headings(md);
    let Some(pos) = all.iter().position(|h| h.2 == heading) else {
        return String::new();
    };
    let level = all[pos].0;
    let mut end = all[pos + 1..]
        .iter()
        .find(|h| h.0 <= level)
        .map_or(lines.len(), |h| h.2);
    // The next heading's anchor line belongs to it.
    if end < lines.len() && end > 0 && lines[end - 1].starts_with("<a id=") {
        end -= 1;
    }
    let mut text = lines[heading..end].join("\n");
    text.truncate(text.trim_end().len());
    text.push('\n');
    text
}

/// What `hd doc NAME` prints for `name` in the package `p`
/// (`cli.doc.name.form`, `cli.doc.name.module`, `cli.doc.name.std`).
/// `Err` holds the names to suggest when NAME names nothing documented
/// (`cli.doc.name.missing`).
pub(crate) fn lookup(p: &Package<'_>, name: &str) -> Result<String, Vec<String>> {
    // Standalone std pages have no package resolution scopes.
    if name == "std" {
        return stdref::page(p, &Exports::new(p), "");
    }
    if let Some(rest) = name.strip_prefix("std.") {
        return stdref::page(p, &Exports::new(p), rest);
    }
    let all = Links::new(p);
    let ex = all.exports();
    let parts: Vec<&str> = name.split('.').collect();
    let found: Option<(usize, &Module<'_>)> = (1..=parts.len()).rev().find_map(|k| {
        let prefix = parts[..k].join(".");
        p.modules
            .iter()
            .find(|m| shown_name(m.path) == prefix)
            .map(|m| (k, m))
    });
    let Some((k, module)) = found else {
        let modules = p.modules.iter().map(|m| shown_name(m.path).to_owned());
        return Err(rank(modules.collect(), name));
    };
    let lines = impls::impl_lines(p.root, p.ifaces);
    let page = |m: &Module<'_>| {
        module_page(
            m,
            p,
            ex,
            &lines,
            (!p.scopes.is_empty()).then_some(&all),
            true,
            false,
        )
        .0
        .md
    };
    let md = page(module);
    if k == parts.len() {
        return Ok(md);
    }
    let item = parts[k..].join(".");
    if let Some(found) = item_section(&md, &item) {
        return Ok(found);
    }
    // A re-exported name prints the declaring item's section
    // (`module.pub-use.identity`).
    let full = module_path(p, module.path);
    if let Some((at, local)) = ex.resolve_item(&full, &item)
        && at != full
        && let Some(d) = p.modules.iter().find(|m| module_path(p, m.path) == at)
        && let Some(found) = item_section(&page(d), &local)
    {
        return Ok(found);
    }
    let shown = shown_name(module.path);
    let own = headings(&md).into_iter().filter(|h| h.0 >= 2).map(|h| h.1);
    let exported = ex.items(&full).into_iter().map(|e| e.0);
    let names = own.chain(exported).map(|n| format!("{shown}.{n}"));
    Err(rank(names.collect(), &item))
}

/// The section of item `item` on a module page, if it has one.
fn item_section(md: &str, item: &str) -> Option<String> {
    let all = headings(md);
    let h = all.iter().find(|h| h.0 >= 2 && h.1 == item)?;
    Some(section(md, h.2))
}
