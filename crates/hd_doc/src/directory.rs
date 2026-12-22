//! One level of the public interface per query, like Go cmd/doc's
//! `packageDoc` and `typeDoc`. Keep names usable as follow-up CLI arguments.
use super::{
    Package,
    exports::Exports,
    items::{Item, Section},
    markup, summary,
};
use hd_base::{HashMap, HashSet, SliceSort as _};
use std::fmt::Write as _;

#[must_use]
pub fn module_summary(text: &str, expand: Option<&dyn Fn(&str) -> String>) -> String {
    // Only the leading comments can be module documentation. Include the
    // first declaration line so a doc comment attached to it stays attached.
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        end += line.len();
        let line = line.trim_start();
        if !line.is_empty() && !line.starts_with(['#', '@']) {
            break;
        }
    }
    let text = &text[..end];
    let doc = hd_syntax::module_doc_text(text, &hd_syntax::lex(text.as_bytes()).tokens);
    summary(&expand.map_or_else(|| doc.clone(), |f| f(&doc)))
}

fn row(out: &mut String, name: &str, sig: &str, doc: &str) {
    out.push_str(name);
    for col in [sig, doc] {
        if !col.is_empty() {
            out.push_str("  ");
            out.push_str(col);
        }
    }
    out.push('\n');
}

fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) struct Interface {
    pub entries: Vec<Item>,
    pub index: HashMap<String, usize>,
}

pub(super) struct Directory<'a> {
    p: &'a Package<'a>,
    pub(super) ex: Exports<'a>,
}

impl<'a> Directory<'a> {
    pub(super) fn new(p: &'a Package<'a>) -> Self {
        Self {
            p,
            ex: Exports::index(p, true),
        }
    }
    fn expand(&self, module: &str) -> Option<&'a dyn Fn(&str) -> String> {
        if module == "std" || module.starts_with("std.") {
            self.p.std_documentation
        } else {
            self.p.documentation
        }
    }
    fn prose(&self, module: &str, text: &str) -> String {
        markup::plain(text, |name| self.ex.source_name(module, name))
    }
    fn doc(&self, module: &str, section: &Section) -> String {
        let doc = self
            .expand(module)
            .map_or_else(|| section.doc.clone(), |f| f(&section.doc));
        self.prose(module, &summary(&doc))
    }
    fn children(&self, module: &str, out: &mut String) {
        for child in self.ex.children(module) {
            if let Some(text) = self.ex.source(&child) {
                let doc = module_summary(text, self.expand(&child));
                row(
                    out,
                    &self.ex.argument(&child),
                    "",
                    &markup::plain(&doc, |name| {
                        Some(if name.starts_with("std.") || name.starts_with("dep.") {
                            name.to_owned()
                        } else {
                            format!("{}.{name}", self.ex.argument(&child))
                        })
                    }),
                );
            }
        }
    }

    fn entry(&self, out: &mut String, module: &str, path: &str, s: &Section) {
        let sig = one_line(
            s.signature
                .text
                .split_once(":\n")
                .map_or(&*s.signature.text, |(head, _)| head),
        );
        row(out, path, &sig, &self.doc(module, s));
    }

    // cost: each interface and its grouped exports are indexed once.
    // A parent needs only the leading comment of each child module.
    pub(super) fn listing(&self, module: &str) -> String {
        let mut out = String::new();
        if module != "std"
            && let Some(text) = self.ex.source(module)
        {
            let intro = module_summary(text, self.expand(module));
            let _ = writeln!(out, "# Module `{}`\n", self.ex.argument(module));
            if !intro.is_empty() {
                let _ = writeln!(out, "{}\n", self.prose(module, &intro));
            }
        }
        self.children(module, &mut out);
        if module == "std" {
            return out;
        }
        let name = self.ex.argument(module);
        if let Some(data) = self.ex.interface(module) {
            for it in &data.entries {
                self.entry(
                    &mut out,
                    module,
                    &format!("{name}.{}", it.section.anchor),
                    &it.section,
                );
            }
        }
        for (public, source, local, _) in self.ex.items(module) {
            let path = format!("{name}.{public}");
            if let Some(data) = self.ex.interface(&source)
                && let Some(&i) = data.index.get(&local)
            {
                self.ex.remember(&source, &local, &path);
                self.entry(&mut out, &source, &path, &data.entries[i].section);
            } else {
                row(
                    &mut out,
                    &path,
                    "",
                    &format!("re-export of {}.{local}", self.ex.argument(&source)),
                );
            }
        }
        out
    }

    fn detail(
        &self,
        source: &str,
        path: &str,
        it: &Item,
        member: Option<&str>,
        all: bool,
    ) -> Option<String> {
        let anchor = &it.section.anchor;
        let mut page = super::Page::default();
        let cx = super::Cx {
            source: Some(&self.ex),
            links: None,
            module: source.to_owned(),
            dir: String::new(),
            here: None,
            item: None,
            facts: None,
        };
        let section = |page: &mut super::Page, level, s: &Section| {
            let mut s = s.clone();
            if let Some(expand) = self.expand(source) {
                s.doc = expand(&s.doc);
            }
            page.section(level, &s, &cx);
        };
        if let Some(key) = member {
            let wanted = format!("{anchor}.{key}");
            for s in &it.members {
                if s.anchor == wanted {
                    section(&mut page, 3, s);
                }
            }
            if page.md.is_empty() {
                let (range, _) = it.section.signature.inline.iter().find(|(_, n)| n == key)?;
                page.md_heading(3, &wanted);
                let _ = writeln!(
                    page.md,
                    "```hd\n{}\n```",
                    it.section.signature.text[range.clone()].trim()
                );
            }
        } else {
            section(&mut page, 2, &it.section);
            let mut block = None;
            for s in &it.members {
                if super::shown_in_declaration(s) {
                    continue;
                }
                if s.block != block {
                    block = s.block;
                    if let Some(head) = block.and_then(|b| it.blocks.get(b)) {
                        let mut head = head.clone();
                        if let Some(expand) = self.expand(source) {
                            head.doc = expand(&head.doc);
                        }
                        page.block_head(&head, it, &cx);
                    }
                }
                if all {
                    section(&mut page, 3, s);
                } else {
                    self.entry(
                        &mut page.md,
                        source,
                        &format!("{path}{}", &s.anchor[anchor.len()..]),
                        s,
                    );
                }
            }
        }
        Some(format!("{}\n", page.md.trim_end()))
    }

    fn item(&self, module: &str, item: &str, all: bool) -> Option<String> {
        let (head, member) = item
            .split_once('.')
            .map_or((item, None), |(a, b)| (a, Some(b)));
        let (source, local) = self
            .ex
            .resolve(module, head)
            .unwrap_or_else(|| (module.to_owned(), head.to_owned()));
        let data = self.ex.interface(&source)?;
        let path = format!("{}.{head}", self.ex.argument(module));
        if let Some(i) = data.index.get(&local) {
            self.ex.remember(&source, &local, &path);
            return self.detail(&source, &path, &data.entries[*i], member, all);
        }
        if member.is_some() {
            return None;
        }
        let suffix = format!(".{head}");
        let mut matches = Vec::new();
        for it in &data.entries {
            if it.members.iter().any(|s| s.anchor.ends_with(&suffix)) {
                matches.push(it);
            }
        }
        if let [it] = matches.as_slice() {
            return self.detail(&source, &path, it, Some(head), all);
        }
        None
    }

    // cost: enumerate public modules once, following only re-exported
    // children. A re-export of an existing declaration is the same hit.
    fn names(&self, wanted: &str, only: Option<&str>) -> (Vec<String>, Vec<String>) {
        let mut pending = std::collections::VecDeque::new();
        if let Some(module) = only {
            pending.push_back(module.to_owned());
        } else {
            pending.extend(
                self.p
                    .modules
                    .iter()
                    .map(|m| super::module_path(self.p, m.path))
                    .filter(|m| self.ex.published(m)),
            );
            if self.ex.source("std").is_some() {
                pending.push_back("std".into());
            }
        }
        let owner = wanted
            .rsplit_once('.')
            .map(|(parent, _)| format!(".{parent}"));
        let mut seen = HashSet::default();
        let mut visited = HashSet::default();
        let mut hits = HashMap::default();
        let mut names = Vec::new();
        let suffix = format!(".{wanted}");
        while let Some(module) = pending.pop_front() {
            if !seen.insert(module.clone()) {
                continue;
            }
            if only.is_none() && (module == "std" || module.starts_with("std.")) {
                pending.extend(self.ex.children(&module));
            }
            if module == "std" {
                continue;
            }
            let prefix = self.ex.argument(&module);
            let mut add = |name: String, source: &str, local: &str| {
                if name.ends_with(&suffix) {
                    let id = (source.to_owned(), local.to_owned());
                    hits.entry(id).or_insert_with(|| name.clone());
                }
                names.push(name);
            };
            add(prefix.clone(), &module, "");
            let mut visit = |source: &str, head: &str, it: &Item| {
                let base = format!("{prefix}.{head}");
                add(base.clone(), source, &it.section.anchor);
                // Several public paths may expose the same type. Visit
                // its members once for an unqualified member search.
                if owner.as_ref().is_some_and(|tail| !base.ends_with(tail))
                    || !visited.insert((source.to_owned(), it.section.anchor.clone()))
                {
                    return;
                }
                for s in &it.members {
                    add(
                        format!("{base}{}", &s.anchor[it.section.anchor.len()..]),
                        source,
                        &s.anchor,
                    );
                }
                for (_, key) in &it.section.signature.inline {
                    add(
                        format!("{base}.{key}"),
                        source,
                        &format!("{}.{key}", it.section.anchor),
                    );
                }
            };
            if let Some(data) = self.ex.interface(&module) {
                for it in &data.entries {
                    visit(&module, &it.section.anchor, it);
                }
            }
            for (head, source, local, _) in self.ex.items(&module) {
                if let Some(data) = self.ex.interface(&source)
                    && let Some(&i) = data.index.get(&local)
                {
                    visit(&source, &head, &data.entries[i]);
                }
            }
        }
        let mut matches: Vec<_> = hits.into_values().collect();
        matches.sort_stable();
        (matches, names)
    }

    fn split(&self, name: &str) -> Option<(String, String)> {
        let mut path = name;
        // At most a module, a declaration and one member.
        for _ in 0..3 {
            let module = if path.starts_with("std.") {
                path.to_owned()
            } else if path == "pkg" {
                self.p.root.to_owned()
            } else {
                format!("{}.{path}", self.p.root)
            };
            if self.ex.source(&module).is_some()
                && (module.starts_with("std.") || self.ex.published(&module))
            {
                return Some((
                    module,
                    name[path.len()..].trim_start_matches('.').to_owned(),
                ));
            }
            path = path.rsplit_once('.')?.0;
        }
        None
    }
}

/// Look up a CLI name, returning either the requested text or suggestions.
/// `std_page` reads a page of the `hd doc --std` set by its stem, as
/// `collections` or `encoding/json`, for `--all` on a std module or type.
pub fn browse(
    p: &Package<'_>,
    name: &str,
    all: bool,
    std_page: &dyn Fn(&str) -> Option<String>,
) -> Result<String, Vec<String>> {
    let dir = Directory::new(p);
    if name == "std" {
        return Ok(dir.listing("std"));
    }
    let mut query = name.to_owned();
    if dir.split(name).is_none()
        && !name.starts_with("std.")
        && !name.starts_with("pkg.")
        && !p.deps.iter().any(|(_, r)| r == p.root)
    {
        let (hits, names) = dir.names(name, None);
        match hits.as_slice() {
            [] => return Err(super::rank(names, name)),
            [unique] => query.clone_from(unique),
            _ => return Ok(format!("{}\n", hits.join("\n"))),
        }
    }
    let Some((module, item)) = dir.split(&query) else {
        return super::lookup(p, &query);
    };
    let std = module.strip_prefix("std.");
    if all && !item.contains('.') {
        // A std module with no page of its own in the set, as the hidden
        // `std.collections.list`, gets its page from its source alone.
        return std
            .and_then(|path| std_section(&super::page_stem(path), &item, std_page))
            .map_or_else(|| super::lookup(p, &query), Ok);
    }
    if item.is_empty() {
        return Ok(dir.listing(&module));
    }
    if let Some(detail) = dir.item(&module, &item, all) {
        return Ok(detail);
    }
    let (hits, names) = dir.names(&item, Some(&module));
    if let [hit] = hits.as_slice()
        && let Some((m, local)) = dir.split(hit)
        && local != item
        && let Some(detail) = dir.item(&m, &local, all)
    {
        return Ok(detail);
    }
    if hits.len() > 1 {
        return Ok(format!("{}\n", hits.join("\n")));
    }
    Err(super::rank(names, &item))
}

/// `hd doc --all std.NAME` (`cli.doc.name.module`): the page `hd doc --std`
/// writes for the module at `stem`, or the section of its item `item`, from
/// its ``## `item` `` heading to the next second-level heading outside a code
/// block. The pages are the ones the std page set holds, with the trait
/// implementations and in-place items a full check of std finds, so
/// `--all` repeats them rather than rendering std again. Cost: one page
/// read and one scan of its lines.
fn std_section(
    stem: &str,
    item: &str,
    std_page: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let md = std_page(stem)?;
    if item.is_empty() {
        return Some(format!("{}\n", md.trim_end()));
    }
    let head = format!("## `{item}`");
    let (mut start, mut at, mut fenced) = (None, 0, false);
    for line in md.split_inclusive('\n') {
        let text = line.trim_end();
        if text.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && text.starts_with("## ") {
            if start.is_some() {
                break;
            }
            if text == head {
                start = Some(at);
            }
        }
        at += line.len();
    }
    Some(format!("{}\n", md[start?..at].trim_end()))
}
