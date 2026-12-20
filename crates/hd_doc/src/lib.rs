#![forbid(unsafe_code)]
//! `hd_doc`: the pages of `hd doc` (spec/cli/command-line.md
//! "Documentation", `f1c55020:future-work/compiler/doc.md`). Each module's page is
//! rendered from its source, whose declarations give the signatures as
//! written and the `##` documentation, and from the package's unit
//! interfaces, which give each type's implementations. Pages are built as
//! strings: the Markdown copies the documentation unchanged, and the HTML
//! holds the same content under the same anchors.

mod entry;
mod exports;
mod html;
mod impls;
mod items;
mod links;
mod lookup;
mod stdref;

use hd_base::HashMap;
use hd_base::SliceSort as _;
use std::fmt::Write as _;
use std::sync::Arc;

use exports::Exports;
use impls::ImplHead;
use items::{Item, Section};
use links::{Links, Site};

pub use hd_resolve::Named;
pub use links::BrokenLink;

/// Local assets. Combine the standalone shell and search with the same
/// document styles and interactions used by the website at compile time.
pub const ASSETS: &[(&str, &[u8])] = &[
    (
        "static/doc.css",
        concat!(include_str!("shell.css"), include_str!("assets/doc.css")).as_bytes(),
    ),
    (
        "static/doc.js",
        concat!(include_str!("assets/doc.js"), include_str!("search.js")).as_bytes(),
    ),
    (
        "fonts/dm-mono-OFL.txt",
        include_bytes!("assets/fonts/dm-mono-OFL.txt"),
    ),
    (
        "fonts/dm-mono-latin.woff2",
        include_bytes!("assets/fonts/dm-mono-latin.woff2"),
    ),
    ("fonts/fonts.css", include_bytes!("assets/fonts/fonts.css")),
    (
        "fonts/inter-OFL.txt",
        include_bytes!("assets/fonts/inter-OFL.txt"),
    ),
    (
        "fonts/inter-latin.woff2",
        include_bytes!("assets/fonts/inter-latin.woff2"),
    ),
];

/// One documented module.
pub struct Module<'a> {
    /// Its path below the package: empty for the root module `src/lib.hd`,
    /// `text` for `src/text.hd`, `main` for `src/main.hd`.
    pub path: &'a str,
    pub text: &'a str,
}

/// What `hd doc` documents.
pub struct Package<'a> {
    /// The package's name, as its manifest gives it.
    pub name: &'a str,
    /// Its module root, the first segment of its module paths in the
    /// interfaces.
    pub root: &'a str,
    pub modules: &'a [Module<'a>],
    /// Full module paths visible to external importers, from the checker.
    pub doc_pages: &'a [String],
    /// The run's unit interface blobs, by unit path.
    pub ifaces: &'a [(String, Arc<[u8]>)],
    /// `--private`: the private items and members too (`cli.doc.private-modules`).
    pub private: bool,
    /// The scope of each module, by its full path (`pkg`'s root module is
    /// the package's `root`): what `` [`NAME`] `` links resolve in
    /// (`cli.doc.link.scope`). Empty leaves every link as written.
    pub scopes: &'a [(String, Vec<(String, Named)>)],
    /// The package's dependencies: each key after `dep.` and the root
    /// module of its package.
    pub deps: &'a [(String, String)],
    /// The standard library's modules, `text` for `std.text`: what
    /// `hd doc std.…` renders (`cli.doc.name.std`) and what links into
    /// `std` check (`cli.doc.link.external`).
    pub std: &'a [Module<'a>],
    /// A preloaded, documentation-only text view. Parsing and metadata
    /// always use the module's original source.
    pub documentation: Option<&'a dyn Fn(&str) -> String>,
    /// The same view of std's modules, whose includes are std's own
    /// (`cli.doc.include.std`).
    pub std_documentation: Option<&'a dyn Fn(&str) -> String>,
}

/// One output file, by its path below the output directory.
#[derive(Debug, PartialEq, Eq)]
pub struct DocFile {
    pub path: String,
    pub text: String,
}

/// The file name of a module's pages without the extension
/// (`cli.doc.files`): `pkg` for the root module (`cli.doc.root-page`),
/// `index/index` for a top-level `index` (`cli.doc.index-module`), else
/// the path with each `.` a `/`.
#[must_use]
pub fn page_stem(module: &str) -> String {
    match module {
        "" => "pkg".to_owned(),
        "index" => "index/index".to_owned(),
        m => m.replace('.', "/"),
    }
}

/// The module's name on its page: `pkg` for the root module.
fn shown_name(module: &str) -> &str {
    if module.is_empty() { "pkg" } else { module }
}

/// The first sentence of a documentation text (`cli.doc.summary`): its
/// first paragraph up to the first `.`, `!` or `?` that ends a sentence
/// outside a code span.
#[must_use]
pub fn summary(doc: &str) -> String {
    let text = doc
        .lines()
        .map(str::trim)
        .take_while(|l| !l.is_empty() && !l.starts_with("```"))
        .collect::<Vec<_>>()
        .join(" ");
    let spans = code_spans(&text);
    let mut span = spans.iter().peekable();
    for (i, c) in text.char_indices() {
        while span.next_if(|&&(_, end)| end <= i).is_some() {}
        if span.peek().is_some_and(|&&(start, _)| start <= i) {
            continue;
        }
        if matches!(c, '.' | '!' | '?')
            && text[i + 1..].chars().next().is_none_or(char::is_whitespace)
        {
            return text[..=i].to_owned();
        }
    }
    text
}

/// The code spans of `text` as `[start, end)` byte ranges, by `CommonMark`
/// 0.31's rule (6.1): a backtick run opens a span only when a later run of
/// the same length closes it, and is literal text otherwise. Each run's
/// next same-length run comes from one backward pass, so the whole is
/// linear, as cmark's per-length memo of scanned runs keeps it.
fn code_spans(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut runs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] == b'`' {
            i += 1;
        }
        if i > start {
            runs.push((start, i));
        } else {
            i += 1;
        }
    }
    let mut closer = vec![None; runs.len()];
    let mut later = HashMap::default();
    for (k, &(start, end)) in runs.iter().enumerate().rev() {
        closer[k] = later.insert(end - start, k);
    }
    let mut spans = Vec::new();
    let mut k = 0;
    while k < runs.len() {
        match closer[k] {
            Some(c) => {
                spans.push((runs[k].0, runs[c].1));
                k = c + 1;
            }
            None => k += 1,
        }
    }
    spans
}

/// A documentation text with each compile-fail doc test labelled in
/// place (`cli.doc.example.compile-fail`): `Does not compile (CODE):`
/// before its fenced `hd` block. Every block is copied as written
/// (`cli.doc.example`).
fn with_examples(doc: &str) -> String {
    let lines: Vec<&str> = doc.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        let Some(info) = t.strip_prefix("```") else {
            out.push(lines[i].to_owned());
            i += 1;
            continue;
        };
        let close = (i + 1..lines.len())
            .find(|&k| lines[k].trim().starts_with("```"))
            .unwrap_or(lines.len());
        let code = (info.trim() == "hd")
            .then(|| {
                lines[i + 1..close].iter().find_map(|l| {
                    l.split_once("# error:")
                        .and_then(|(_, c)| c.split_whitespace().next())
                })
            })
            .flatten();
        if let Some(code) = code {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(format!("Does not compile ({code}):"));
        }
        let end = close.min(lines.len().saturating_sub(1));
        out.extend(lines[i..=end].iter().map(|l| (*l).to_owned()));
        i = end + 1;
    }
    out.join("\n")
}

/// One entry of a list of links: the code shown, where it links to in the
/// Markdown and in the HTML page, and its summary in each form.
struct Entry {
    code: String,
    md_href: String,
    html_href: String,
    md: String,
    html: String,
}

/// The two forms of one page, built together.
#[derive(Default)]
struct Page {
    md: String,
    html: String,
    /// Anchors and Markdown byte ranges for named lookup. Record a
    /// type's range after its methods and each method's before impls.
    sections: Vec<(String, std::ops::Range<usize>)>,
    /// The page's items for the sidebar: kind group and anchor.
    toc: Vec<html::Outline>,
    /// The level of the heading the next documentation text sits under;
    /// 0 before any, for the module's own documentation under its title.
    level: usize,
}

/// An item's sidebar group and its badge, from its signature's keyword.
fn kind_of(signature: &str) -> (&'static str, &'static str) {
    for word in signature.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        match word {
            "struct" => return ("struct", "struct"),
            "enum" => return ("enum", "enum"),
            "type" => return ("type", "type"),
            "trait" => return ("trait", "trait"),
            "fn" => return ("fn", "fn"),
            "let" => return ("let", "let"),
            _ => {}
        }
    }
    ("let", "item")
}

impl Page {
    fn heading(&mut self, level: usize, anchor: &str, badge: Option<&str>) -> usize {
        let id = html::escape(anchor);
        let _ = writeln!(self.md, "<a id=\"{id}\"></a>");
        let start = self.md.len();
        self.level = level;
        let _ = writeln!(self.md, "{} `{anchor}`\n", "#".repeat(level));
        let badge = badge.map_or_else(String::new, |b| {
            format!("<span class=\"kind {b}\">{b}</span>")
        });
        let _ = writeln!(
            self.html,
            "<h{level} id=\"{id}\">{badge}<a class=\"anchor\" href=\"#{id}\"><code>{id}</code></a></h{level}>"
        );
        start
    }
    /// A member's heading in the Markdown page only; the HTML page shows
    /// the member as a signature row (`Page::signature`).
    fn md_heading(&mut self, level: usize, anchor: &str) -> usize {
        let id = html::escape(anchor);
        let _ = writeln!(self.md, "<a id=\"{id}\"></a>");
        let start = self.md.len();
        self.level = level;
        let _ = writeln!(self.md, "{} `{anchor}`\n", "#".repeat(level));
        start
    }
    /// Documentation text, in its Markdown form and in the form the HTML
    /// page renders (their links differ in the extension of the pages).
    fn text(&mut self, md: &str, html: &str) {
        if md.trim().is_empty() {
            return;
        }
        // Headings in documentation nest under the heading it sits under:
        // the module title (h1) or the item's own heading, as in rustdoc.
        let by = self.level.max(1);
        let _ = writeln!(self.md, "{}\n", html::nest_headings(md, by));
        self.html
            .push_str(&html::blocks(&html::nest_headings(html, by)));
    }
    /// An item's signature. A member (`row`: its anchor, and whether it is
    /// a method) renders in HTML as one highlighted row with its `§`
    /// anchor, the form every field, variant and method shares.
    fn signature(&mut self, sig: &items::Signature, row: Option<(&str, bool)>, cx: &Cx<'_, '_>) {
        let method = row.filter(|r| r.1).map(|r| r.0);
        // cost: advance through the source and its sorted type spans once.
        // Markdown stays in declaration order. Only HTML groups the methods.
        let mut at = 0;
        let mut md = String::new();
        let mut html = String::new();
        let result = method.and_then(|_| sig.text.find(" -> "));
        // The syntax highlighter sees fragments between type links. A
        // generic method's opening parenthesis can be in a later fragment.
        if let Some(anchor) = method
            && let Some((prefix, rest)) = sig.text.split_once("fn ")
        {
            let name = html::method_name(anchor);
            if rest.starts_with(name) {
                let start = prefix.len() + "fn ".len();
                at = start + name.len();
                md.push_str(&html::escape(&sig.text[..at]));
                html.push_str(&html::highlight(&sig.text[..start]));
                let _ = write!(
                    html,
                    "<span class=\"hl-function\">{}</span>",
                    html::escape(name)
                );
            }
        }
        let mut types = sig.types.iter().peekable();
        let mut methods = html::TraitMethods::default();
        let mut linked = false;
        for part in 0..=sig.members.len() {
            let end = sig.members.get(part).map_or(sig.text.len(), |m| m.0);
            let out = match part.checked_sub(1) {
                Some(index) => methods.target(sig.members[index].1, &mut html),
                None => &mut html,
            };
            while let Some(range) = types.next_if(|r| r.start < end) {
                let path = &sig.text[range.clone()];
                let Some((m, h)) = cx
                    .links
                    .and_then(|l| l.signature(path, &cx.site("md"), &cx.site("html")))
                else {
                    continue;
                };
                if result.is_some_and(|arrow| range.start > arrow)
                    && let Some(local) = h.strip_prefix('#')
                    && let Some(row) = self.toc.last_mut()
                {
                    row.returns.insert(local.to_owned());
                }
                let before = &sig.text[at..range.start];
                md.push_str(&html::escape(before));
                out.push_str(&html::highlight(before));
                let _ = write!(
                    md,
                    "<a href=\"{}\">{}</a>",
                    html::escape(&m),
                    html::escape(path)
                );
                let _ = write!(
                    out,
                    "<a href=\"{}\">{}</a>",
                    html::escape(&h),
                    html::highlight(path)
                );
                linked = true;
                at = range.end;
            }
            md.push_str(&html::escape(&sig.text[at..end]));
            out.push_str(&html::highlight(&sig.text[at..end]));
            at = end;
        }
        if let Some(anchor) = method {
            let id = html::escape(anchor);
            if let Some(row) = self.toc.last_mut() {
                row.methods.push(anchor.to_owned());
            }
            self.level = 3;
            let _ = writeln!(self.md, "<h3 id=\"{id}\"><code>{md}</code></h3>\n");
            let _ = writeln!(
                self.html,
                "<h3 id=\"{id}\" class=\"method\"><code>{html}</code> <a class=\"anchor\" href=\"#{id}\" aria-label=\"Link to {id}\">§</a></h3>"
            );
            return;
        }
        if linked {
            let _ = writeln!(
                self.md,
                "<pre><code class=\"language-hd\">{md}</code></pre>\n"
            );
        } else {
            let _ = writeln!(self.md, "```hd\n{}\n```\n", sig.text);
        }
        if let Some((anchor, _)) = row {
            let id = html::escape(anchor);
            self.level = 3;
            let _ = writeln!(
                self.html,
                "<h3 id=\"{id}\" class=\"method\"><code>{html}</code> <a class=\"anchor\" href=\"#{id}\" aria-label=\"Link to {id}\">§</a></h3>"
            );
            return;
        }
        methods.render(&mut self.html, &html);
    }

    /// Stable buckets for re-export summaries. Keep detail
    /// headings and their anchors independent of the summary list.
    fn groups(&mut self, entries: impl Iterator<Item = (&'static str, Entry)>) {
        let mut groups = HashMap::<_, Vec<Entry>>::default();
        for (kind, row) in entries {
            groups.entry(kind).or_default().push(row);
        }
        for (kind, title) in [("item", "Re-exports"), ("module", "Modules")]
            .into_iter()
            .chain(html::GROUPS)
        {
            if let Some(rows) = groups.get(kind) {
                let _ = writeln!(self.md, "## {title}\n");
                if kind == "module" {
                    self.toc.push(html::Outline::new("module", "Modules"));
                    self.html.push_str("<h2 id=\"module-list\">Modules</h2>\n");
                } else {
                    let _ = writeln!(self.html, "<h2>{title}</h2>");
                }
                self.links(rows);
            }
        }
    }
    /// A list of links to items and modules, each with its summary.
    fn links(&mut self, entries: &[Entry]) {
        if entries.is_empty() {
            return;
        }
        self.html.push_str("<ul class=\"entries\">\n");
        for e in entries {
            let tail = |summary: &str| {
                if summary.is_empty() {
                    String::new()
                } else {
                    format!(": {summary}")
                }
            };
            // Every row has its summary cell, so the column rule runs
            // the table's height.
            let summary = format!("<span class=\"summary\">{}</span>", html::inline(&e.html));
            // An entry with no page to link to shows as code.
            if e.md_href.is_empty() {
                let _ = writeln!(self.md, "- `{}`{}", e.code, tail(&e.md));
                let _ = writeln!(
                    self.html,
                    "<li><code>{}</code>{summary}</li>",
                    html::escape(&e.code),
                );
                continue;
            }
            let _ = writeln!(self.md, "- [`{}`]({}){}", e.code, e.md_href, tail(&e.md));
            let _ = writeln!(
                self.html,
                "<li><a href=\"{}\"><code>{}</code></a>{summary}</li>",
                html::escape(&e.html_href),
                html::escape(&e.code),
            );
        }
        self.md.push('\n');
        self.html.push_str("</ul>\n");
    }
    /// An item's trait implementations, after its methods so every method
    /// sits in one place (`cli.doc.impls.order`). Markdown lists the
    /// heads. HTML shows each as an open block, as rustdoc does: the head
    /// with the trait and the type linked, then each method the trait
    /// documents, with its signature, its summary and a link to the
    /// trait's full entry.
    fn impls(&mut self, heads: &[(ImplHead, Vec<Section>)], owner: &str, cx: &Cx<'_, '_>) {
        if heads.is_empty() {
            return;
        }
        self.html
            .push_str("<h3 class=\"members-title\">Trait implementations</h3>\n");
        let link = |path: &str, module: &str| {
            let at = |ext| Site {
                module,
                ..cx.site(ext)
            };
            cx.links
                .and_then(|l| l.signature(path, &at("md"), &at("html")))
                .map(|(_, h)| h)
        };
        let a = |href: Option<String>, text: &str| match href {
            Some(href) => format!(
                "<a href=\"{}\">{}</a>",
                html::escape(&href),
                html::highlight(text)
            ),
            None => html::highlight(text),
        };
        for (h, methods) in heads {
            let _ = writeln!(self.md, "- {}", h.line());
            let trait_path = &h.trait_path;
            let trait_href = link(trait_path, &cx.module);
            let id: String = format!("{owner}.impl-{}{}", h.trait_name, h.args)
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || "._-".contains(c) {
                        c
                    } else {
                        '-'
                    }
                })
                .collect();
            let badge = if h.derived {
                " <span class=\"derived\">derived</span>"
            } else {
                ""
            };
            let _ = writeln!(
                self.html,
                "<details class=\"impl\" open><summary><h4 id=\"{id}\" class=\"impl-head\"><code>{}{}{}{}{}</code>{badge} <a class=\"anchor\" href=\"#{id}\" aria-label=\"Link to {id}\">§</a></h4></summary><div class=\"impl-items\">",
                html::highlight("impl "),
                a(trait_href.clone(), &h.trait_name),
                html::highlight(&h.args),
                html::highlight(" for "),
                a(Some(format!("#{owner}")), &h.self_ty),
            );
            for m in methods {
                let name = html::method_name(&m.anchor);
                let more = link(&format!("{trait_path}.{name}"), &cx.module)
                    .or_else(|| trait_href.clone());
                let summary = summary(&m.doc);
                let (_, summary) = cx.in_module(&summary, &h.trait_module);
                let _ = writeln!(
                    self.html,
                    "<div class=\"member impl-method\" data-method=\"{}\"><h4 class=\"method\"><code>{}</code></h4>",
                    html::escape(name),
                    linked_html(&m.signature, Some(name), &h.trait_module, cx),
                );
                if !summary.is_empty() {
                    let more = more.map_or_else(String::new, |href| {
                        format!(
                            " <a class=\"read-more\" href=\"{}\">Read more</a>",
                            html::escape(&href)
                        )
                    });
                    let _ = writeln!(self.html, "<p>{}{more}</p>", html::inline(&summary));
                }
                self.html.push_str("</div>\n");
            }
            self.html.push_str("</div></details>\n");
        }
        self.md.push('\n');
    }
    fn section(&mut self, level: usize, s: &Section, cx: &mut Cx<'_, '_>) -> usize {
        let mut start = self.md.len();
        let member = level > 2;
        if !s.method {
            if member {
                start = self.md_heading(level, &s.anchor);
            } else {
                let badge = (level == 2).then(|| {
                    let (group, badge) = kind_of(&s.signature.text);
                    self.toc.push(html::Outline::new(group, &s.anchor));
                    badge
                });
                start = self.heading(level, &s.anchor, badge);
            }
        }
        let row = (member || s.method).then_some((s.anchor.as_str(), s.method));
        self.signature(&s.signature, row, cx);
        let doc = with_examples(&s.doc);
        let (md, html) = cx.both(&doc);
        self.text(&md, &html);
        start
    }
}

/// A signature as highlighted HTML, the function `name` marked and its
/// type names linked from the module `module`.
/// cost: one pass over the signature and its sorted type spans.
fn linked_html(
    sig: &items::Signature,
    name: Option<&str>,
    module: &str,
    cx: &Cx<'_, '_>,
) -> String {
    let mut out = String::new();
    let mut at = 0;
    let site = |ext| Site {
        module,
        ..cx.site(ext)
    };
    if let Some(name) = name
        && let Some(start) = sig.text.find(&format!("fn {name}"))
    {
        let start = start + "fn ".len();
        out.push_str(&html::highlight(&sig.text[..start]));
        let _ = write!(
            out,
            "<span class=\"hl-function\">{}</span>",
            html::escape(name)
        );
        at = start + name.len();
    }
    let from = at;
    for range in sig.types.iter().filter(|r| r.start >= from) {
        let path = &sig.text[range.clone()];
        let Some((_, href)) = cx
            .links
            .and_then(|l| l.signature(path, &site("md"), &site("html")))
        else {
            continue;
        };
        out.push_str(&html::highlight(&sig.text[at..range.start]));
        let _ = write!(
            out,
            "<a href=\"{}\">{}</a>",
            html::escape(&href),
            html::highlight(path)
        );
        at = range.end;
    }
    out.push_str(&html::highlight(&sig.text[at..]));
    out
}

/// What a module page is built against.
struct Cx<'a, 'b> {
    /// The links of the package; `None` copies link text unchanged.
    links: Option<&'a Links<'b>>,
    module: String,
    /// The directory the text is read from, and the page it is on.
    dir: String,
    here: Option<String>,
}

impl Cx<'_, '_> {
    fn site(&self, ext: &'static str) -> Site<'_> {
        Site {
            module: &self.module,
            dir: &self.dir,
            here: self.here.as_deref(),
            ext,
        }
    }

    fn both(&self, text: &str) -> (String, String) {
        self.in_module(text, &self.module)
    }

    /// A documentation text with its links resolved, for the Markdown page
    /// and for the HTML page.
    fn in_module(&self, text: &str, module: &str) -> (String, String) {
        let Some(links) = self.links else {
            return (text.to_owned(), text.to_owned());
        };
        let at = |ext| Site {
            module,
            ..self.site(ext)
        };
        (
            links.resolve(text, &at("md")),
            links.resolve(text, &at("html")),
        )
    }
}

/// The path of the directory of a page stem: `shop` for `shop/cart`.
fn dir_of(stem: &str) -> String {
    stem.rsplit_once('/')
        .map_or_else(String::new, |(d, _)| d.to_owned())
}

/// One module's page (`cli.doc.page.exports`, `cli.doc.item.headings`), and its module
/// documentation's summary. `dir` is where the text is read from, which is
/// the page's own directory unless the page is copied elsewhere
/// (`llms-full.txt`); `links` resolves `` [`NAME`] ``. `foreign` marks a
/// std module, whose path is already its full path.
fn module_page(
    m: &Module<'_>,
    p: &Package<'_>,
    ex: &Exports<'_>,
    impl_lines: &impls::ImplLines,
    links: Option<&Links<'_>>,
    in_place: bool,
    foreign: bool,
) -> (Page, String) {
    let parse = hd_syntax::parse(m.text.as_bytes());
    let mut module_doc = hd_syntax::module_doc_text(m.text, &parse.tokens);
    let collect = if links.is_some() {
        items::linked_items
    } else {
        items::items
    };
    let full = if foreign {
        m.path.to_owned()
    } else {
        module_path(p, m.path)
    };
    let mut items: Vec<(String, Item)> =
        collect(m.text, &parse, p.private, foreign || p.root == "std")
            .into_iter()
            .map(|item| (full.clone(), item))
            .collect();
    for (public, source, name, _) in ex.items(&full) {
        if ex
            .home(&source, &name)
            .is_some_and(|(at, alias)| at == &full && alias == &public)
            && let Some(mut it) = ex.inline_item(&source, &name, links.is_some())
        {
            it.section.anchor.clone_from(&public);
            for member in &mut it.members {
                if let Some(tail) = member.anchor.strip_prefix(&name) {
                    member.anchor = format!("{public}{tail}");
                }
            }
            items.push((source, it));
        }
    }
    let expand = if foreign || p.root == "std" {
        p.std_documentation
    } else {
        p.documentation
    };
    if let Some(expand) = expand {
        module_doc = expand(&module_doc);
        for (_, item) in &mut items {
            item.section.doc = expand(&item.section.doc);
            for member in &mut item.members {
                member.doc = expand(&member.doc);
            }
        }
    }
    for (source, it) in &mut items {
        if let Some(lines) = it
            .type_name
            .as_ref()
            .and_then(|t| impl_lines.get(&(source.clone(), t.clone())))
        {
            it.section.impls.clone_from(lines);
        }
    }
    let name = shown_name(m.path);
    let stem = page_stem(m.path);
    let mut cx = Cx {
        links,
        module: full.clone(),
        dir: if in_place {
            dir_of(&stem)
        } else {
            String::new()
        },
        here: in_place.then_some(stem),
    };
    let mut page = Page::default();
    let _ = writeln!(page.md, "# Module `{name}`\n");
    html::module_heading(&mut page.html, p.name, Some(name));
    let doc = with_examples(&module_doc);
    let (md, html) = cx.both(&doc);
    page.text(&md, &html);
    // cost: bucket each declaration once in source order. The same
    // fixed list of kinds orders both page formats and the outline.
    let mut groups = HashMap::<_, Vec<_>>::default();
    for (source, it) in &items {
        groups
            .entry(kind_of(&it.section.signature.text).0)
            .or_default()
            .push((source, it));
    }
    for (source, it) in html::GROUPS
        .into_iter()
        .flat_map(|(key, _)| groups.remove(key).unwrap_or_default())
    {
        page.html.push_str("<section class=\"item\">\n");
        cx.module.clone_from(source);
        let start = page.section(2, &it.section, &mut cx);
        // Each trait implementation with the methods its trait documents,
        // read from the trait's declaration.
        let heads: Vec<(ImplHead, Vec<Section>)> = it
            .section
            .impls
            .iter()
            .map(|h| {
                let methods = ex
                    .inline_item(&h.trait_module, &h.trait_name, links.is_some())
                    .map_or_else(Vec::new, |t| {
                        t.members.into_iter().filter(|m| m.method).collect()
                    });
                (h.clone(), methods)
            })
            .collect();
        let mut first_method = true;
        let mut first_field = true;
        let mut block = None;
        // Whether an inherent block's disclosure is open in the HTML.
        let mut open_block = false;
        let is_trait = kind_of(&it.section.signature.text).0 == "trait";
        // A trait's undocumented methods stay in its signature: they are
        // listed only so its implementations can show them.
        for member in it
            .members
            .iter()
            .filter(|m| !(is_trait && m.doc.is_empty()))
        {
            if !member.method && first_field {
                first_field = false;
                let title = match kind_of(&it.section.signature.text).0 {
                    "struct" => "Fields",
                    "enum" => "Variants",
                    _ => "Members",
                };
                let _ = writeln!(page.html, "<h3 class=\"members-title\">{title}</h3>");
            }
            if member.method {
                let name = &it.section.anchor;
                if first_method {
                    first_method = false;
                    html::method_tools(
                        &mut page.html,
                        name,
                        it.members
                            .iter()
                            .filter(|m| m.method && !(is_trait && m.doc.is_empty()))
                            .count()
                            + heads.iter().map(|(_, m)| m.len()).sum::<usize>(),
                    );
                }
                // Each inherent `impl` block's head before its methods:
                // `impl List[T]`, then `impl[T < Ord] List[T]`.
                if member.block != block {
                    block = member.block;
                    if open_block {
                        page.html.push_str("</div></details>\n");
                        open_block = false;
                    }
                    if let Some(head) = block.and_then(|b| it.blocks.get(b))
                        && head.text != it.section.signature.text
                    {
                        let _ = writeln!(page.md, "`{}`\n", head.text);
                        let _ = writeln!(
                            page.html,
                            "<details class=\"impl\" open><summary><h4 class=\"impl-head\"><code>{}</code></h4></summary><div class=\"impl-items\">",
                            linked_html(head, None, &cx.module, &cx)
                        );
                        open_block = true;
                    }
                }
                let _ = writeln!(
                    page.html,
                    "<div class=\"member\" data-method=\"{}\">",
                    html::escape(html::method_name(&member.anchor))
                );
            } else {
                page.html.push_str("<div class=\"member field\">\n");
            }
            let at = page.section(3, member, &mut cx);
            page.sections
                .push((member.anchor.clone(), at..page.md.len()));
            page.html.push_str("</div>\n");
        }
        if open_block {
            page.html.push_str("</div></details>\n");
        }
        page.impls(&heads, &it.section.anchor, &cx);
        page.sections
            .push((it.section.anchor.clone(), start..page.md.len()));
        page.html.push_str("</section>\n");
    }
    cx.module.clone_from(&full);
    // Re-exports with a separate page have no local declaration. Keep their summaries after
    // the content, without duplicating the module's own items.
    page.groups(reexports(p, ex, &cx, &full).into_iter());
    (page, summary(&module_doc))
}

/// Link re-exports to the declaring page. Resolve names there, but
/// relativize the links from the page displaying the summary
/// (`cli.doc.reexport.link`).
fn reexports(
    p: &Package<'_>,
    ex: &Exports<'_>,
    cx: &Cx<'_, '_>,
    full: &str,
) -> Vec<(&'static str, Entry)> {
    let below = format!("{}.", p.root);
    let mut out = Vec::new();
    for (code, path, summary) in ex.modules(full) {
        if !ex.published(&path) {
            continue;
        }
        let Some(local) = path.strip_prefix(&below) else {
            continue;
        };
        let stem = page_stem(local);
        let (md, html) = cx.in_module(&summary, &path);
        out.push((
            "module",
            Entry {
                code,
                md,
                html,
                md_href: links::href(&stem, None, &cx.site("md")),
                html_href: links::href(&stem, None, &cx.site("html")),
            },
        ));
    }
    for (public, module, name, found) in ex.items(full) {
        let own = found && (module == p.root || module.starts_with(&below));
        let (md_href, html_href) = if own {
            let (home, anchor) = match ex.home(&module, &name) {
                Some((at, alias)) if at == full && *alias == public => continue,
                Some((at, alias)) => (at, alias),
                None => (&module, &name),
            };
            let stem = page_stem(home.strip_prefix(&below).unwrap_or(""));
            let href = |ext| links::href(&stem, Some(anchor), &cx.site(ext));
            (href("md"), href("html"))
        } else {
            // A std item, by the path the reference documents it under.
            let link = ex
                .reference(full, &public)
                .or_else(|| ex.reference(&module, &name));
            let link = link.unwrap_or_default();
            (link.clone(), link)
        };
        let (kind, md, html) = if let Some((kind, summary)) = ex.summary(&module, &name) {
            let (md, html) = cx.in_module(&summary, &module);
            (kind, md, html)
        } else {
            let tail = format!("re-export of `{module}.{name}`");
            ("item", tail.clone(), tail)
        };
        out.push((
            kind,
            Entry {
                code: public,
                md_href,
                html_href,
                md,
                html,
            },
        ));
    }
    out
}

/// The documentation pages and the links they could not resolve.
pub struct Rendered {
    pub files: Vec<DocFile>,
    /// Public re-exports without exactly one full item on their published
    /// page. The website generator checks this even for unlinked items.
    pub export_errors: Vec<String>,
    /// Each link that names no documented item, once
    /// (`cli.doc.link.broken`). The pages are complete all the same.
    pub broken: Vec<BrokenLink>,
}

/// `text`, a module's summary, with its links resolved from the output
/// directory in the pages of `ext`.
fn from_root(links: &Links<'_>, text: &str, module: &str, ext: &str) -> String {
    links.resolve(
        text,
        &Site {
            module,
            dir: "",
            here: None,
            ext,
        },
    )
}

/// Every output file of `hd doc` (`cli.doc.files`): each module's pages,
/// the entry page, `llms.txt` and `llms-full.txt`.
#[must_use]
pub fn render(p: &Package<'_>) -> Rendered {
    let impl_lines = impls::impl_lines(p.root, p.ifaces);
    let all = Links::new(p);
    let ex = all.exports();
    let links = (!p.scopes.is_empty()).then_some(&all);
    let mut modules: Vec<&Module<'_>> = p
        .modules
        .iter()
        .filter(|m| ex.published(&module_path(p, m.path)))
        .collect();
    // `cli.doc.llms-full`: the root module first, the others in path order.
    modules.sort_stable_by(|a, b| (!a.path.is_empty(), a.path).cmp(&(!b.path.is_empty(), b.path)));
    let mut files = Vec::new();
    let mut index = Page::default();
    let mut definitions = HashMap::default();
    let mut exports = Vec::new();
    let mut entries = Vec::new();
    let mut llms_modules = String::new();
    let mut full = String::new();
    let mut root_summary = String::new();
    let nav: Vec<(String, String)> = modules
        .iter()
        .map(|m| (shown_name(m.path).to_owned(), page_stem(m.path)))
        .collect();
    for m in &modules {
        let (page, sum) = module_page(m, p, ex, &impl_lines, links, true, false);
        let stem = page_stem(m.path);
        let name = shown_name(m.path);
        let module = module_path(p, m.path);
        // Count full item headings, independently of the links and summary
        // rows. A re-export can point to a page later in the index.
        for row in &page.toc {
            if row.kind != "module" {
                *definitions
                    .entry((module.clone(), row.anchor.clone()))
                    .or_insert(0usize) += 1;
            }
        }
        let prefix = format!("{}.", p.root);
        for (public, source, item, found) in ex.items(&module) {
            if found && (source == p.root || source.starts_with(&prefix)) {
                let target = ex.home(&source, &item).cloned().unwrap_or((source, item));
                exports.push((module.clone(), public, target));
            }
        }
        let (sum_md, sum_html) = match links {
            Some(l) => (
                from_root(l, &sum, &module, "md"),
                from_root(l, &sum, &module, "html"),
            ),
            None => (sum.clone(), sum),
        };
        if m.path.is_empty() {
            root_summary.clone_from(&sum_md);
        }
        let tail = if sum_md.is_empty() {
            String::new()
        } else {
            format!(": {sum_md}")
        };
        let _ = writeln!(llms_modules, "- [{name}]({stem}.md){tail}");
        // Keep the root page link. Nested pages live on their parent
        // and in the flat llms index, independent of their rendered names.
        if !m.path.contains('.') {
            entries.push(Entry {
                code: name.to_owned(),
                md_href: format!("{stem}.md"),
                html_href: format!("{stem}.html"),
                md: sum_md,
                html: sum_html,
            });
        }
        if !full.is_empty() {
            full.push('\n');
        }
        // The pages of `llms-full.txt` are read from the output directory.
        full.push_str(&module_page(m, p, ex, &impl_lines, links, false, false).0.md);
        let title = format!("Module {name} - {}", p.name);
        files.push(DocFile {
            path: format!("{stem}.md"),
            text: page.md,
        });
        files.push(DocFile {
            path: format!("{stem}.html"),
            text: html::page(
                &html::Shell {
                    title: &title,
                    package: p.name,
                    modules: &nav,
                    here: Some(&stem),
                    toc: &page.toc,
                },
                &page.html,
            ),
        });
    }
    let _ = writeln!(index.md, "# {}\n", p.name);
    html::module_heading(&mut index.html, p.name, None);
    if !root_summary.is_empty() {
        let summary = links.map_or_else(
            || root_summary.clone(),
            |l| from_root(l, &root_summary, p.root, "html"),
        );
        let _ = writeln!(index.html, "<p>{}</p>", html::inline(&summary));
    }
    index.html.push_str("<h2>Modules</h2>\n");
    index.links(&entries);
    files.push(DocFile {
        path: "index.md".to_owned(),
        text: index.md,
    });
    files.push(DocFile {
        path: "index.html".to_owned(),
        text: html::page(
            &html::Shell {
                title: p.name,
                package: p.name,
                modules: &nav,
                here: None,
                toc: &[],
            },
            &index.html,
        ),
    });
    let mut llms = format!("# {}\n\n", p.name);
    if !root_summary.is_empty() {
        let _ = writeln!(llms, "> {root_summary}\n");
    }
    let _ = write!(llms, "## Modules\n{llms_modules}");
    files.push(DocFile {
        path: "llms.txt".to_owned(),
        text: llms,
    });
    files.push(DocFile {
        path: "llms-full.txt".to_owned(),
        text: full,
    });
    let export_errors = exports
        .into_iter()
        .filter_map(|(module, public, target)| {
            let count = definitions.get(&target).copied().unwrap_or(0);
            (count != 1).then(|| {
                format!(
                    "{module}.{public} has {count} full entries at {}#{}",
                    target.0, target.1
                )
            })
        })
        .collect();
    Rendered {
        files,
        export_errors,
        broken: links.map_or_else(Vec::new, Links::broken),
    }
}

/// A module's full path: the package's `root` for the root module.
fn module_path(p: &Package<'_>, path: &str) -> String {
    if path.is_empty() {
        p.root.to_owned()
    } else {
        format!("{}.{path}", p.root)
    }
}

/// What `hd doc NAME` prints (`cli.doc.name`): the Markdown of one item's
/// section, of a whole module page, or of a standard library entry. `Err`
/// holds the names to suggest when NAME names nothing documented.
pub fn lookup(p: &Package<'_>, name: &str) -> Result<String, Vec<String>> {
    lookup::lookup(p, name)
}

pub use entry::{ItemEntry, entry_at};
use lookup::rank;

#[cfg(test)]
mod tests;
