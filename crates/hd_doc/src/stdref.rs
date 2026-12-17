//! `hd doc std.MODULE.ITEM` (`cli.doc.name.std`): a standard library
//! module or item, rendered from the `lib/std` source in `Package::std` by
//! the renderer that user packages use. An item's reference link is the
//! `spec/std` link its documentation holds.

use std::fmt::Write as _;

use crate::exports::{Exports, std_path};
use crate::items::{self, Item, Section};
use crate::{Module, Package, impls, module_page, rank};

/// The module `path` (`std.text`) of `Package::std`.
fn module<'a>(p: &'a Package<'a>, path: &str) -> Option<&'a Module<'a>> {
    let short = path.strip_prefix("std.")?;
    p.std.iter().find(|m| m.path == short)
}

/// Whether `path` (`std.text`) is `std` or one of its modules.
pub(crate) fn has_module(p: &Package<'_>, path: &str) -> bool {
    path == "std" || module(p, path).is_some()
}

/// The sections of a module: each item and each member.
fn sections(items: &[Item]) -> impl Iterator<Item = &Section> {
    items
        .iter()
        .flat_map(|it| std::iter::once(&it.section).chain(&it.members))
}

/// The module's items, as `hd doc` documents them.
fn read(m: &Module<'_>) -> Vec<Item> {
    items::items(m.text, &hd_syntax::parse(m.text.as_bytes()), false, true)
}

/// Where `item` (`name` or `Type.name`) of module `m` is documented: the
/// items of `m` when it declares the head name, else, through its
/// `pub use` (`module.pub-use.identity`), those of the declaring module,
/// with the item's name there. A module's child modules are no part of it.
fn home(p: &Package<'_>, ex: &Exports<'_>, m: &Module<'_>, item: &str) -> (Vec<Item>, String) {
    let own = read(m);
    if sections(&own).any(|s| s.anchor == item) {
        return (own, item.to_owned());
    }
    if let Some((at, local)) = ex.resolve_item(&std_path(m.path), item)
        && let Some(d) = module(p, &at)
    {
        return (read(d), local);
    }
    (own, item.to_owned())
}

/// The sections `item` names: `name` or `Type.name`, or else, with no
/// such section, the members called `name` of any type.
fn named<'a>(items: &'a [Item], item: &str) -> Vec<&'a Section> {
    let exact: Vec<&Section> = sections(items).filter(|s| s.anchor == item).collect();
    if !exact.is_empty() || item.contains('.') {
        return exact;
    }
    let tail = format!(".{item}");
    sections(items)
        .filter(|s| s.anchor.ends_with(&tail))
        .collect()
}

/// The target of the first `spec/std` link in a documentation text, as
/// `spec/std/text.md#r-std-text.string.split`.
fn spec_link(doc: &str) -> Option<&str> {
    let rest = &doc[doc.find("spec/std/")?..];
    let end = rest.find(|c: char| c == ')' || c.is_whitespace())?;
    Some(&rest[..end])
}

/// The reference link of a module: the file of the first link its items
/// carry.
fn module_link(items: &[Item]) -> Option<&str> {
    sections(items)
        .find_map(|s| spec_link(&s.doc))
        .map(|l| l.split_once('#').map_or(l, |(file, _)| file))
}

/// The page of `std.MODULE.ITEM` (`cli.doc.name.std.output`), where `rest`
/// is `MODULE.ITEM`, ITEM is `name` or `Type.name`, and a `MODULE` alone
/// gives the module's whole page. `Err` holds the names to suggest
/// (`cli.doc.name.missing`).
pub(crate) fn page(p: &Package<'_>, ex: &Exports<'_>, rest: &str) -> Result<String, Vec<String>> {
    let parts: Vec<&str> = rest.split('.').collect();
    let found = (1..=parts.len()).rev().find_map(|k| {
        let path = format!("std.{}", parts[..k].join("."));
        module(p, &path).map(|m| (k, m))
    });
    let Some((k, m)) = found else {
        let modules = p.std.iter().map(|m| format!("std.{}", m.path)).collect();
        return Err(rank(modules, &format!("std.{rest}")));
    };
    let shown = format!("std.{}", m.path);
    let items = read(m);
    if k == parts.len() {
        let doc = Module {
            path: &shown,
            text: m.text,
        };
        let lines = impls::impl_lines(p.root, &[]);
        let (page, _) = module_page(&doc, p, ex, &lines, None, false, true);
        // The sources link the specification from `lib/std`.
        let mut out = spec_paths(&page.md, false);
        if let Some(link) = module_link(&items) {
            let _ = writeln!(out, "Reference: [{shown}]({link})");
        }
        return Ok(out);
    }
    let item = parts[k..].join(".");
    let (items, local) = home(p, ex, m, &item);
    let found = named(&items, &local);
    if found.is_empty() {
        let own = read(m);
        let own = sections(&own).map(|s| format!("{shown}.{}", s.anchor));
        let exported = ex
            .items(&std_path(m.path))
            .into_iter()
            .map(|e| format!("{shown}.{}", e.0));
        return Err(rank(
            own.chain(exported).collect(),
            &format!("{shown}.{item}"),
        ));
    }
    let mut out = String::new();
    for (i, s) in found.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let _ = write!(out, "```hd\n{}\n```\n\n", s.signature.text);
        let summary = crate::summary(&s.doc);
        if !summary.is_empty() {
            let _ = write!(out, "{summary}\n\n");
        }
        // A re-exported item shows its public path.
        let public = if local == item { &s.anchor } else { &item };
        let link = spec_link(&s.doc).or_else(|| module_link(&items));
        if let Some(link) = link.map(str::to_owned).or_else(|| public_link(m)) {
            let _ = writeln!(out, "Reference: [{shown}.{public}]({link})");
        }
    }
    Ok(out)
}

/// Normalize links from any depth under lib/std. Keep examples verbatim.
/// cost: scan each line and each link destination once.
pub(crate) fn spec_paths(md: &str, publish: bool) -> String {
    let mut out = String::with_capacity(md.len());
    let mut fenced = false;
    for line in md.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            out.push_str(line);
        } else if fenced {
            out.push_str(line);
        } else {
            let mut rest = line;
            while let Some((prefix, target)) = rest.split_once("](") {
                out.push_str(prefix);
                out.push_str("](");
                let path = target.trim_start_matches("../");
                if !path.starts_with("spec/") {
                    rest = target;
                } else if publish {
                    let Some((reference, tail)) = path.split_once(')') else {
                        rest = target;
                        break;
                    };
                    out.push_str(&published(reference));
                    out.push(')');
                    rest = tail;
                } else {
                    rest = path;
                }
            }
            out.push_str(rest);
        }
    }
    out
}

/// Package pages are standalone. The CLI prints source references, but
/// a browser needs the published page with the same rule anchor.
pub(crate) fn published(reference: &str) -> String {
    let path = reference
        .replacen("spec/lang/", "spec/", 1)
        .replacen(".md", ".html", 1);
    format!("https://herringtondarkholme.github.io/hd-lang/{path}")
}

/// Index exact names and the first member of each short name, matching
/// `named` without rescanning the module for every signature.
#[derive(Default)]
pub(crate) struct References {
    pub module: Option<String>,
    pub names: hd_base::HashMap<String, Option<String>>,
}

impl References {
    pub fn new(items: &[Item]) -> Self {
        let mut names = hd_base::HashMap::default();
        for s in sections(items) {
            let url = spec_link(&s.doc).map(str::to_owned);
            if let Some((_, short)) = s.anchor.split_once('.') {
                names.entry(short.to_owned()).or_insert_with(|| url.clone());
            }
            names.insert(s.anchor.clone(), url);
        }
        Self {
            module: module_link(items).map(str::to_owned),
            names,
        }
    }
}

/// The reference of the module an item is named through, for a
/// re-exported item whose own module the reference has no page for.
fn public_link(m: &Module<'_>) -> Option<String> {
    module_link(&read(m)).map(str::to_owned)
}
