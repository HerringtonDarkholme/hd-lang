//! Static pages. All URLs are relative to the actual output file.
use super::*;
use crate::items::Signature;
use markup::{escape, prose};
pub(crate) struct Shell<'a> {
    pub kind: Option<&'a str>,
    pub intro: &'a str,
    /// The labels of the page's lifecycle marks, beside its title
    /// (`cli.doc.lifecycle`).
    pub marks: &'a str,
    pub title: &'a str,
    pub package: &'a str,
    /// Each module's shown name and page stem.
    pub modules: &'a [(String, String)],
    /// The stem of the page's module, marked in the module tree; `None`
    /// for the entry page.
    pub here: Option<&'a str>,
    /// The page's own stem, below the output directory: `fs/struct.Entry`.
    pub path: &'a str,
    /// The page's outline, under **On this page**; empty for none.
    pub outline: &'a str,
    /// What the top bar shows (`cli.doc.top-bar`).
    pub bar: &'a crate::Bar<'a>,
}

/// The heading a kind of item is listed under, in sidebar order.
pub(crate) const GROUPS: [(&str, &str); 7] = [
    ("struct", "Structs"),
    ("enum", "Enums"),
    ("trait", "Traits"),
    ("type", "Type Aliases"),
    ("fn", "Functions"),
    ("let", "Constants"),
    ("builtin", "Built-in Types"),
];

pub(super) fn slug(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase()
}

fn icon(kind: &str) -> String {
    match kind {
        "enum" => view!("enum"),
        "trait" => view!("trait"),
        "fn" => view!("fn"),
        "struct" => view!("struct"),
        "module" => view!("folder"),
        _ => view!("type"),
    }
}

fn link(href: &str, label: &str) -> String {
    format!("<a href=\"{}\">{}</a>", escape(href), escape(label))
}

/// cost: one pass to index paths and one pass to write the module tree
/// per page. The stack holds at most one entry per ancestor. Each page
/// contains its complete local navigation, even with scripting off.
pub(super) fn page(shell: &Shell<'_>, body: &str) -> String {
    use std::fmt::Write as _;
    let root = "../".repeat(shell.path.matches('/').count());
    let package = escape(shell.package);
    let mut side = String::new();
    let mut path = None;
    let mut parents = HashMap::default();
    for (name, stem) in shell.modules {
        parents.insert(name.as_str(), stem);
        if shell.here == Some(stem) {
            path = Some(name.as_str());
        }
    }
    // The module order is segment-sorted once. Close branches iteratively
    // so a deeply nested package never consumes the native stack.
    let mut stack: Vec<&str> = Vec::new();
    for (i, (name, stem)) in shell.modules.iter().enumerate() {
        while stack.last().is_some_and(|p| {
            !name
                .strip_prefix(*p)
                .is_some_and(|tail| tail.starts_with('.'))
        }) {
            stack.pop();
            side.push_str("</details>");
        }
        let prefix = format!("{name}.");
        let branch = shell
            .modules
            .get(i + 1)
            .is_some_and(|(next, _)| next.starts_with(&prefix));
        if branch {
            let open = path.is_some_and(|n| n == name || n.starts_with(&prefix));
            side.push_str(if open {
                "<details open><summary>"
            } else {
                "<details><summary>"
            });
        }
        let active = shell.here == Some(stem);
        side.push_str(&view!(
            "module",
            active = if active { " active" } else { "" },
            current = if active { " aria-current=\"page\"" } else { "" },
            href = format!("{root}{}.html", escape(stem)),
            name = escape(
                stack
                    .last()
                    .and_then(|p| name.strip_prefix(*p))
                    .and_then(|s| s.strip_prefix('.'))
                    .unwrap_or(name)
            )
        ));
        if branch {
            side.push_str("</summary>");
            stack.push(name);
        }
    }
    side.push_str(&"</details>".repeat(stack.len()));
    let home = format!("{root}index.html");
    let mut crumb = link(&home, "API reference");
    let sep = view!("separator");
    let mut ns = String::new();
    let mut leaf = package.clone();
    if let Some(name) = path {
        let item = shell.here != Some(shell.path);
        let mut trail = vec![(shell.package.to_owned(), home.clone())];
        if name != "pkg" {
            for end in name.match_indices('.').map(|(i, _)| i).chain([name.len()]) {
                let part = &name[..end];
                if let Some(stem) = parents.get(part) {
                    trail.push((
                        part.rsplit('.').next().unwrap_or(part).to_string(),
                        format!("{root}{stem}.html"),
                    ));
                }
            }
        } else if !item {
            trail.push((name.to_owned(), format!("{root}pkg.html")));
        }
        if item {
            leaf = escape(shell.path.rsplit('.').next().unwrap_or(shell.path));
            if name == "pkg" {
                trail[0].1 = format!("{root}pkg.html");
            }
        } else if let Some((last, _)) = trail.pop() {
            leaf = escape(&last);
        }
        for (part, url) in &trail {
            let anchor = link(url, part);
            crumb.push_str(&sep);
            crumb.push_str(&anchor);
            ns.push_str(&anchor);
            ns.push('.');
        }
    }
    let _ = write!(crumb, "{sep}<b aria-current=\"page\">{leaf}</b>");
    let header = if let Some(kind) = shell.kind {
        let label = match kind {
            "fn" => "Function",
            "type" => "Type alias",
            "let" => "Constant",
            "struct" => "Struct",
            "trait" => "Trait",
            "enum" => "Enum",
            _ => "Built-in type",
        };
        view!(
            "item",
            icon = icon(kind),
            kind = label,
            id = leaf,
            ns = ns,
            marks = shell.marks
        )
    } else {
        let title = if ns.is_empty() {
            leaf
        } else {
            format!("<span class=\"ns\">{ns}</span>{leaf}")
        };
        // A module or package page carries a label row too, so a shared
        // title prefix sits at the same place on every page.
        view!(
            "intro",
            icon = icon("module"),
            kind = if shell.here.is_some() {
                "Module"
            } else {
                "Package"
            },
            title = format!("{title}{}", shell.marks),
            docs = shell.intro
        )
    };
    let body = format!("{header}{body}");
    let reading = view!("reading", crumb = crumb, body = body);
    // Every page has the same reading width: the split grid keeps the
    // rail's column even when a page has no outline to put in it.
    let content = if shell.outline.is_empty() {
        view!("split", reading = reading)
    } else {
        view!("detail", reading = reading, outline = shell.outline)
    };
    let bar = shell.bar;
    let nav = if bar.site_nav.is_some() {
        String::new()
    } else {
        let mut links = String::new();
        for (name, url) in bar.links {
            let _ = write!(links, "<a href=\"{}\">{}</a>", escape(url), escape(name));
        }
        view!("nav", root = root, links = links)
    };
    let mut tools = String::new();
    if let Some(version) = bar.version {
        let _ = write!(tools, "<span class=\"version\">v{}</span>", escape(version));
    }
    if let Some(url) = bar.repository {
        let (label, icon) = if url.starts_with("https://github.com/") {
            ("GitHub", view!("github"))
        } else {
            ("Repository", view!("repository"))
        };
        let _ = write!(
            tools,
            "<a href=\"{}\" aria-label=\"{label}\" title=\"{label}\">{icon}</a>",
            escape(url)
        );
    }
    view!(
        "page",
        root = root,
        title = escape(shell.title),
        package = package,
        side = side,
        nav = nav,
        site = bar.site_nav.unwrap_or(""),
        tools = tools,
        content = content
    )
}

fn heading(id: &str, title: &str, count: usize) -> String {
    view!("heading", id = id, title = title, count = count.to_string())
}
fn outline(title: &str, count: usize, links: &str, open: bool) -> String {
    view!(
        "outline",
        title = title,
        count = count.to_string(),
        links = links,
        open = if open { " open" } else { "" }
    )
}

pub(super) fn directory(page: &mut Page, groups: &mut HashMap<&str, Vec<Entry>>, package: bool) {
    let mut jumps = String::new();
    let mut sections = String::new();
    for (kind, title) in GROUPS
        .into_iter()
        .chain([("module", "Modules"), ("item", "Re-exports")])
    {
        let Some(entries) = groups.remove(kind) else {
            continue;
        };
        if entries.is_empty() {
            continue;
        }
        let id = slug(title);
        let count = entries.len();
        let icon = icon(kind);
        let mut rows = String::new();
        let mut links = String::new();
        for entry in entries {
            let name = escape(&entry.code);
            // A deprecated name is struck through and keeps its link.
            let deprecated = entry
                .marks
                .iter()
                .any(|m| m.kind == hd_resolve::MarkKind::Deprecated);
            let shown = if deprecated {
                format!("<s>{name}</s>{}", marks::labels(&entry.marks))
            } else {
                format!("{name}{}", marks::labels(&entry.marks))
            };
            let url = escape(&entry.html_href);
            let (tag, href, arrow) = if url.is_empty() {
                ("div", String::new(), String::new())
            } else {
                links.push_str(&link(&entry.html_href, &entry.code));
                ("a", format!(" href=\"{url}\""), view!("arrow"))
            };
            // A row is one link. Flatten links in its summary to avoid nested anchors.
            let summary = markup::summary_html(&entry.html);
            let anchor = entry
                .anchor
                .as_ref()
                .map_or_else(String::new, |a| format!(" id=\"{}\" data-item", escape(a)));
            rows.push_str(&view!(
                "symbol",
                tag = tag,
                kind = kind,
                anchor = anchor,
                href = href,
                name = name,
                shown = shown,
                icon = icon,
                summary = summary,
                arrow = arrow
            ));
        }
        let mut h = heading(&id, title, count);
        if package {
            h = format!("<div class=\"bar titlebar\" data-filter=\"modules\">{h}</div>");
        } else {
            if !links.is_empty() {
                page.outline
                    .push_str(&outline(title, count, &links, jumps.is_empty()));
            }
            let _ = write!(
                jumps,
                "<a href=\"#{id}\">{icon}{title} <small>{count}</small></a>"
            );
        }
        sections.push_str(&view!("directory", id = id, heading = h, rows = rows));
    }
    if !jumps.is_empty() {
        page.html.push_str(&view!("kinds", links = jumps));
    }
    page.html.push_str(&sections);
}

#[derive(Default)]
struct Members {
    groups: String,
    jumps: String,
    rail: String,
}

impl Members {
    fn group(&mut self, id: &str, title: &str, count: usize, rows: &str, rail: &str) {
        if rows.is_empty() {
            return;
        }
        let _ = write!(
            self.jumps,
            "<a href=\"#{id}\">{title} <small>{count}</small> ↓</a>"
        );
        self.groups.push_str(&view!(
            "group",
            id = id,
            heading = heading(id, title, count),
            rows = rows
        ));
        if rail.is_empty() {
            let _ = write!(self.rail, "<a class=\"cap\" href=\"#{id}\">{title}</a>");
        } else {
            self.rail.push_str(rail);
        }
    }
}

/// The keys of a function's requirement row (`fn f() -> T $ A, B[X = Y]`),
/// without their bindings, skipping the function's own row parameters.
/// cost: one pass over the signature text.
fn requirement_keys(sig: &Signature) -> Vec<&str> {
    let text = &sig.text;
    let mut depth = 0i32;
    let mut row = None;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '$' if depth == 0 && text[..i].ends_with(' ') => row = Some(i + 1),
            _ => {}
        }
    }
    let Some(row) = row else { return Vec::new() };
    let mut keys = Vec::new();
    let mut depth = 0i32;
    let mut start = row;
    for (i, c) in text[row..].char_indices().map(|(i, c)| (i + row, c)) {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            _ => {}
        }
        if (c == ',' && depth == 0) || i + c.len_utf8() == text.len() {
            let end = if c == ',' { i } else { text.len() };
            let key = text[start..end].trim();
            let name = key.split(['[', ' ', '\n']).next().unwrap_or_default();
            if !name.is_empty() && !sig.generic_names.iter().any(|g| g == name) {
                keys.push(name);
            }
            start = i + 1;
        }
    }
    keys
}

/// A function's documentation with a generated `Requirements` section
/// before its first authored section: each key of its requirement row,
/// linked, with the trait's summary (owner, 2026-12-20).
fn with_requirements(doc: &str, sig: &Signature, module: &str, cx: &Cx<'_, '_>) -> String {
    // A key that resolves to no declaration is a row parameter of the
    // function or its trait, not a requirement to provide.
    let Some(links) = cx.links else {
        return doc.to_owned();
    };
    let mut section = String::new();
    for key in requirement_keys(sig) {
        let Some(id) = links.symbol(module, key) else {
            continue;
        };
        let summary = id
            .rsplit_once('.')
            .and_then(|(home, name)| links.exports().summary(home, name))
            .map(|(_, s)| s)
            .filter(|s| !s.is_empty());
        let _ = match summary {
            Some(s) => writeln!(section, "- [`{key}`]: {s}"),
            None => writeln!(section, "- [`{key}`]"),
        };
    }
    if section.is_empty() {
        return doc.to_owned();
    }
    let section = format!("# Requirements\n\n{section}");
    let at = doc
        .match_indices("\n# ")
        .next()
        .map_or(doc.len(), |(i, _)| i + 1);
    let (before, after) = doc.split_at(at);
    let before = before.trim_end();
    let gap = if before.is_empty() { "" } else { "\n\n" };
    let tail = if after.is_empty() { "" } else { "\n" };
    format!("{before}{gap}{section}{tail}{after}")
}

/// A section's annotation lines, each a code element of its own, then a
/// newline, so they stand above the declaration as written.
fn annotations(s: &Section, module: &str, cx: &Cx<'_, '_>, indent: &str) -> String {
    s.annotations.iter().fold(String::new(), |mut out, note| {
        let _ = writeln!(
            out,
            "{indent}<code class=\"annot\">{}</code>",
            signature::render(note, module, cx, note.text.len())
        );
        out
    })
}

fn member(
    s: &Section,
    id: &str,
    module: &str,
    cx: &Cx<'_, '_>,
    outer: &signature::Generics<'_>,
    contract: Option<&str>,
    provided: bool,
) -> String {
    let name = escape(s.anchor.rsplit('.').next().unwrap_or(&s.anchor));
    let sig = &s.signature;
    let signature = signature::render_in(sig, module, cx, sig.text.len(), outer);
    let text = if contract.is_some() {
        summary(&s.doc)
    } else if s.method {
        with_requirements(&with_examples(&s.doc), sig, module, cx)
    } else {
        with_examples(&s.doc)
    };
    let mut docs = prose(
        &markup::nest_headings(&cx.in_module(&text, module).1, 3),
        &format!("{id}."),
        &mut String::new(),
        cx.facts,
    );
    if let Some(url) = contract {
        let _ = write!(
            docs,
            "<a class=\"read-more\" href=\"{}\">Read more</a>",
            escape(url)
        );
    }
    let mut tag = marks::labels(&s.marks);
    if provided {
        tag.push_str("<small class=\"tag\">provided</small>");
    }
    let docs = marks::under_summary(&docs, &marks::notices(&s.marks, module, cx));
    let notes = annotations(s, module, cx, "");
    let notes = if notes.is_empty() {
        notes
    } else {
        format!("<pre class=\"annots\">{}</pre>", notes.trim_end())
    };
    view!(
        "member",
        id = escape(id),
        name = name,
        annotations = notes,
        signature = signature,
        tag = tag,
        width = signature::width(&sig.text),
        docs = docs
    )
}

fn impl_block(
    id: &str,
    head: &str,
    doc: &str,
    derived: bool,
    rows: &str,
    facts: Option<&std::cell::RefCell<crate::data::Shown>>,
) -> String {
    let docs = if doc.is_empty() {
        String::new()
    } else {
        format!(
            "<div class=\"implDocs\">{}</div>",
            prose(
                &markup::nest_headings(doc, 2),
                &format!("{id}."),
                &mut String::new(),
                facts,
            )
        )
    };
    let tag = if derived {
        " <small class=\"tag\">derived</small>"
    } else {
        ""
    };
    view!(
        "block",
        id = id,
        head = head,
        docs = docs,
        tag = tag,
        rows = rows
    )
}

fn inherent(it: &Item, cx: &Cx<'_, '_>, out: &mut Members) {
    let mut rows = String::new();
    let mut rail = String::new();
    let mut count = 0;
    let mut seen = hd_base::HashSet::default();
    for block in it.members.chunk_by(|a, b| a.block == b.block) {
        let Some(head) = block[0].block.and_then(|i| it.blocks.get(i)) else {
            continue;
        };
        // The first declared method identifies a block independently of
        // identical headers, documentation edits and other blocks' positions.
        let id = format!("impl-{}-{}", block[0].anchor, identity(&head.text));
        let mut links = String::new();
        let mut body = String::new();
        let outer = signature::generics(head);
        for s in block {
            let anchor = if seen.insert(&s.anchor) {
                s.anchor.clone()
            } else {
                format!("{}.{}", s.anchor, identity(&head.text))
            };
            body.push_str(&member(s, &anchor, &cx.module, cx, &outer, None, false));
            links.push_str(&link(
                &format!("#{anchor}"),
                s.anchor.rsplit('.').next().unwrap_or(&s.anchor),
            ));
        }
        let docs = if head.doc == it.section.doc {
            String::new()
        } else {
            cx.both(&head.doc).1
        };
        let label = head
            .doc
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .unwrap_or(&head.text);
        let title = link(&format!("#{id}"), label);
        rail.push_str(&outline(&title, block.len(), &links, count == 0));
        rows.push_str(&impl_block(
            &id,
            &signature::render(head, &cx.module, cx, head.text.len()),
            &docs,
            false,
            &body,
            cx.facts,
        ));
        count += block.len();
    }
    if count > 0 {
        out.rail
            .push_str("<a class=\"cap\" href=\"#inherent\">Inherent methods</a>");
    }
    out.group("inherent", "Inherent methods", count, &rows, &rail);
}

fn traits(heads: &[(ImplHead, Vec<Section>)], owner: &str, cx: &Cx<'_, '_>, out: &mut Members) {
    let mut rows = String::new();
    let mut rail = String::new();
    let mut count = 0;
    for (h, methods) in heads {
        let source = cx.links.and_then(|l| l.implementations.written(h));
        let href = signature::href(cx, &cx.module, &h.trait_path);
        let label = format!("{}{}", h.trait_name, h.args);
        let id = format!(
            "{owner}.impl-{}-{}",
            h.trait_module,
            identity(&format!("{label} for {}", h.self_ty))
        );
        let mut body = String::new();
        let mut links = String::new();
        // An associated type is a member like a method: a signature row
        // with its anchor, listed in the outline (owner, 2026-12-20).
        let outer = source.map_or_default(|w| signature::generics(&w.head));
        let mut bindings = 0;
        if let Some(w) = source {
            for binding in &w.bindings {
                let name = binding
                    .text
                    .trim_start()
                    .trim_start_matches("type ")
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or_default();
                let anchor = format!("{id}.{name}");
                body.push_str(&view!(
                    "member",
                    id = escape(&anchor),
                    name = escape(name),
                    annotations = "",
                    signature =
                        signature::render_in(binding, &w.module, cx, binding.text.len(), &outer),
                    tag = "",
                    width = signature::width(&binding.text),
                    docs = ""
                ));
                links.push_str(&link(&format!("#{anchor}"), name));
                bindings += 1;
            }
        }
        for m in methods {
            let name = m.anchor.rsplit('.').next().unwrap_or(&m.anchor);
            let anchor = format!("{id}.{name}");
            let url = signature::href(cx, &cx.module, &format!("{}.{name}", h.trait_path))
                .or_else(|| href.clone());
            body.push_str(&member(
                m,
                &anchor,
                &h.trait_module,
                cx,
                &outer,
                url.as_deref(),
                m.signature.provided && source.is_some_and(|w| !w.methods.contains(name)),
            ));
            links.push_str(&link(&format!("#{anchor}"), name));
        }
        let title = link(&format!("#{id}"), &label);
        rail.push_str(&outline(&title, bindings + methods.len(), &links, false));
        let name = href.map_or_else(
            || markup::highlight(&h.trait_name),
            |url| link(&url, &h.trait_name),
        );
        if source.is_none() {
            cx.shown(
                &format!("impl {}{} for {}", h.trait_name, h.args, h.self_ty),
                &[],
            );
        }
        let head = format!(
            "{}{name}{}{}{}",
            markup::highlight("impl "),
            markup::highlight(&h.args),
            markup::highlight(" for "),
            link(&format!("#{owner}"), &h.self_ty)
        );
        let (head, doc) = source.map_or_else(
            || (head, String::new()),
            |w| {
                (
                    signature::render(&w.head, &w.module, cx, w.head.text.len()),
                    cx.in_module(&w.head.doc, &w.module).1,
                )
            },
        );
        rows.push_str(&impl_block(&id, &head, &doc, h.derived, &body, cx.facts));
        count += bindings + methods.len();
    }
    if !rows.is_empty() {
        out.rail
            .push_str("<a class=\"cap\" href=\"#traits\">Trait methods</a>");
    }
    out.group("traits", "Trait methods", count, &rows, &rail);
}

// Injective over UTF-8, including punctuation and the escape marker itself.
fn identity(text: &str) -> String {
    let mut id = String::new();
    for c in text.bytes() {
        if c.is_ascii_alphanumeric() {
            id.push(char::from(c));
        } else {
            let _ = write!(id, "-{c:02x}");
        }
    }
    id
}

/// The lifecycle marks on a page (`cli.doc.lifecycle`): a label beside
/// the marked name, and each message under the summary.
pub(super) mod marks {
    use super::{Cx, escape, markup};
    use crate::items::Lifecycle;
    use std::fmt::Write as _;

    /// The labels beside a marked name.
    pub(crate) fn labels(marks: &[Lifecycle]) -> String {
        let mut out = String::new();
        for m in marks {
            let _ = write!(out, "<small class=\"tag {0}\">{0}</small>", m.label());
        }
        out
    }

    /// One paragraph for each mark with a message, its links resolved in
    /// `module`.
    pub(crate) fn notices(marks: &[Lifecycle], module: &str, cx: &Cx<'_, '_>) -> String {
        let mut out = String::new();
        for m in marks {
            if let Some(message) = &m.message {
                let _ = write!(
                    out,
                    "<p class=\"notice {}\"><b>{}:</b> {}</p>",
                    m.label(),
                    escape(m.title()),
                    markup::inline(&cx.in_module(message, module).1)
                );
            }
        }
        out
    }

    /// The end of the opening paragraph of rendered documentation, which
    /// holds its summary; 0 when it opens with something else.
    pub(crate) fn opening(docs: &str) -> usize {
        if docs.starts_with("<p>") {
            docs.find("</p>").map_or(0, |i| i + 4)
        } else {
            0
        }
    }

    /// `docs` with `notices` after its opening paragraph.
    pub(crate) fn under_summary(docs: &str, notices: &str) -> String {
        let (summary, rest) = docs.split_at(opening(docs));
        format!("{summary}{notices}{rest}")
    }
}

/// cost: a fixed number of passes over the members, then one visit to
/// each displayed trait method and each indexed public implementor.
pub(super) fn item(
    it: &Item,
    kind: &'static str,
    heads: &[(ImplHead, Vec<Section>)],
    cx: &Cx<'_, '_>,
) -> ItemPage {
    let name = &it.section.anchor;
    let sig = &it.section.signature;
    let outer = signature::generics(sig);
    let mut rail = format!(
        "<a class=\"totop\" href=\"#top\">↑ {} overview</a>",
        escape(name)
    );
    let text = if kind == "fn" {
        with_requirements(&with_examples(&it.section.doc), sig, &cx.module, cx)
    } else {
        with_examples(&it.section.doc)
    };
    let doc = cx.both(&text).1;
    let docs = prose(&markup::nest_headings(&doc, 1), "", &mut rail, cx.facts);
    if !rail.contains("href=\"#doc-") && it.members.is_empty() && heads.is_empty() {
        rail.clear();
    }
    let (intro, docs) = docs.split_at(marks::opening(&docs));
    let notices = marks::notices(&it.section.marks, &cx.module, cx);
    let mut out = Members::default();
    let method_names: hd_base::HashSet<_> = it
        .members
        .iter()
        .filter(|s| s.method)
        .map(|s| &s.anchor)
        .collect();
    let fields = match kind {
        "struct" => "Fields",
        "enum" => "Variants",
        // A trait's associated type has no default (`grammar.trait.associated-type`).
        _ => "Required associated types",
    };
    for (id, title, method, provided) in [
        ("fields", fields, false, false),
        ("required", "Required methods", true, false),
        ("provided", "Provided methods", true, true),
    ] {
        let mut rows = String::new();
        let mut links = String::new();
        let mut count = 0;
        for s in it
            .members
            .iter()
            .filter(|s| s.block.is_none() && s.method == method && s.signature.provided == provided)
        {
            let anchor = if !method && method_names.contains(&s.anchor) {
                format!("field-{}", s.anchor)
            } else {
                s.anchor.clone()
            };
            rows.push_str(&member(s, &anchor, &cx.module, cx, &outer, None, false));
            links.push_str(&link(
                &format!("#{anchor}"),
                s.anchor.rsplit('.').next().unwrap_or(&s.anchor),
            ));
            count += 1;
        }
        out.group(
            id,
            title,
            count,
            &rows,
            &outline(title, count, &links, true),
        );
    }
    // A fact type's `@annotate` line is its own group, after its members,
    // so the declaration shows only the type (`cli.doc.annotations.fact`).
    if let Some(fact) = &it.section.fact {
        let note = items::fact_note(fact, &it.section.signature);
        let docs = prose(
            &cx.in_module(&note, &cx.module).1,
            "fact.",
            &mut String::new(),
            cx.facts,
        );
        let row = view!(
            "member",
            id = "annotate",
            name = "annotate",
            annotations = "",
            signature = signature::render(fact, &cx.module, cx, fact.text.len()),
            tag = "",
            width = signature::width(&fact.text),
            docs = docs
        );
        out.group(
            "fact",
            "Fact type",
            1,
            &row,
            &outline("Fact type", 1, &link("#annotate", "annotate"), true),
        );
    }
    inherent(it, cx, &mut out);
    traits(heads, name, cx, &mut out);
    if kind == "trait"
        && let Some(l) = cx.links
        && let Some(entries) = l
            .implementations
            .implementors
            .get(&(cx.module.clone(), name.clone()))
    {
        let mut rows = String::new();
        let mut count = 0;
        for ((module, ty), h) in entries {
            let Some(target) = l.local_item(module, ty, &cx.site("html")) else {
                continue;
            };
            let code = if let Some(w) = l.implementations.written(h) {
                signature::render(&w.head, &w.module, cx, w.head.text.len())
            } else {
                cx.shown(
                    &format!("impl {}{} for {}", h.trait_name, h.args, h.self_ty),
                    &[],
                );
                format!(
                    "{}{}",
                    markup::highlight(&format!("impl {}{} for ", h.trait_name, h.args)),
                    link(&target, &h.self_ty)
                )
            };
            let _ = write!(rows, "<div class=\"implementor\"><code>{code}</code></div>");
            count += 1;
        }
        if count > 0 {
            out.group(
                "implementors",
                "Implementors",
                count,
                &format!("<p class=\"scope\">Public implementations in this package.</p>{rows}"),
                "",
            );
        }
    }
    rail.push_str(&out.rail);
    let ty = if kind == "trait" { "Self" } else { name };
    let members = if out.groups.is_empty() {
        String::new()
    } else {
        view!(
            "methods",
            name = escape(name),
            ty = escape(ty),
            links = out.jumps,
            groups = out.groups
        )
    };
    // A trait's declaration is one block, as rustdoc shows it: the header and
    // associated types, then the required and provided method signatures
    // under a comment each (owner, 2026-12-20).
    let end = sig
        .members
        .iter()
        .find(|(_, k)| *k != items::TraitMember::Type)
        .map_or(sig.text.len(), |(at, _)| *at);
    // Each signature is its own code element inside the one block, so each
    // keeps its page-data key (data/<page>.json) and its facts.
    let mut decl = format!(
        "{}<code>{}</code>",
        annotations(&it.section, &cx.module, cx, ""),
        signature::render(sig, &cx.module, cx, end)
    );
    let mut methods = String::new();
    let mut count = 0;
    if kind == "trait" {
        for (provided, title) in [(false, "Required methods"), (true, "Provided methods")] {
            let mut lines = String::new();
            for m in it
                .members
                .iter()
                .filter(|s| s.method && s.signature.provided == provided)
            {
                let _ = write!(
                    lines,
                    "\n{}    <code>{}</code>",
                    annotations(m, &cx.module, cx, "    "),
                    signature::render_in(
                        &m.signature,
                        &cx.module,
                        cx,
                        m.signature.text.len(),
                        &outer
                    )
                );
                count += 1;
            }
            if !lines.is_empty() {
                let _ = write!(
                    methods,
                    "\n\n    <span class=\"tok comment\"># {title}</span>{lines}"
                );
            }
        }
    }
    // A long trait folds its methods behind a toggle inside the block, as
    // rustdoc does; it works without JavaScript.
    if sig.members.len() > 5 {
        let _ = write!(
            decl,
            "\n<details class=\"fold\"><summary><span class=\"show\">Show</span><span class=\"hide\">Hide</span> {count} methods</summary>{}</details>",
            methods.trim_start_matches('\n')
        );
    } else {
        decl.push_str(&methods);
    }
    let width = if kind == "fn" {
        format!(" signature {}", signature::width(&sig.text))
    } else {
        String::new()
    };
    let html = format!(
        "{intro}{notices}{}",
        view!(
            "declaration",
            width = width,
            decl = decl,
            docs = docs,
            members = members
        )
    );
    ItemPage {
        name: name.clone(),
        kind,
        html,
        outline: rail,
        marks: marks::labels(&it.section.marks),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_impl_ids_follow_their_members_across_reordering() {
        let source = include_str!("../../../spec/conformance/cli/doc-layout/src/lib.hd");
        let parse = hd_testkit::parse(source.as_bytes());
        let mut items = items::linked_items(source, &parse, false, false);
        let line = items
            .iter_mut()
            .find(|it| it.section.anchor == "Line")
            .expect("fixture has Line");
        let cx = Cx {
            source: None,
            links: None,
            module: "shop".into(),
            dir: String::new(),
            here: None,
            item: None,
            facts: None,
        };
        let mut before = Members::default();
        inherent(line, &cx, &mut before);
        line.members.reverse();
        let mut after = Members::default();
        inherent(line, &cx, &mut after);
        for (method, title) in [("new", "Construction"), ("price", "Pricing")] {
            let anchor = format!("impl-Line.{method}-{}", identity("impl Line"));
            for page in [&before, &after] {
                assert!(
                    page.rail
                        .contains(&format!("href=\"#{anchor}\">{title}</a>"))
                );
                let (_, block) = page
                    .groups
                    .split_once(&format!("id=\"{anchor}\""))
                    .expect("matching block");
                assert!(
                    block
                        .split("</details>")
                        .next()
                        .is_some_and(|b| b.contains(&format!("id=\"Line.{method}\"")))
                );
            }
        }
    }
}
