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
            .find(|m| shown_name(m.path) == prefix && ex.published(&module_path(p, m.path)))
            .map(|m| (k, m))
    });
    let Some((k, module)) = found else {
        let modules = p
            .modules
            .iter()
            .filter(|m| ex.published(&module_path(p, m.path)))
            .map(|m| shown_name(m.path).to_owned());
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
            None,
        )
        .0
    };
    let rendered = page(module);
    if k == parts.len() {
        return Ok(rendered.md);
    }
    let item = parts[k..].join(".");
    if let Some(found) = item_section(&rendered, &item) {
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
    let own = rendered.sections.into_iter().map(|(anchor, _)| anchor);
    let exported = ex.items(&full).into_iter().map(|e| e.0);
    let names = own.chain(exported).map(|n| format!("{shown}.{n}"));
    Err(rank(names.collect(), &item))
}

/// The section of item `item` on a module page, if it has one.
fn item_section(page: &super::Page, item: &str) -> Option<String> {
    let (_, range) = page.sections.iter().find(|(name, _)| name == item)?;
    Some(format!("{}\n", page.md[range.clone()].trim_end()))
}
