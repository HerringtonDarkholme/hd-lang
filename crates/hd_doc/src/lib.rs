#![forbid(unsafe_code)]
//! `hd_doc`: the pages of `hd doc` (spec/cli/command-line.md
//! "Documentation", `f1c55020:future-work/compiler/doc.md`). Each module's page is
//! rendered from its source, whose declarations give the signatures as
//! written and the `##` documentation, and from the package's unit
//! interfaces, which give each type's implementations. Pages are built as
//! strings: the Markdown copies the documentation unchanged, and the HTML
//! holds the same content under the same anchors.

mod data;
mod entry;
mod exports;
mod facts;
#[macro_use]
mod template;
mod impls;
mod items;
mod links;
mod lookup;
mod markup;
mod pages;
mod signature;
mod stdref;

use hd_base::HashMap;
use hd_base::SliceSort as _;
use std::fmt::Write as _;
use std::sync::Arc;

use exports::Exports;
use impls::ImplHead;
use items::{Item, Section};
use links::{Links, Site};

pub use facts::{ExampleFacts, Examples, Fact, Spot};
pub use hd_resolve::Named;
pub use links::BrokenLink;

/// The same prebuilt bundle and fonts work over file: and HTTP.
pub const ASSETS: &[(&str, &[u8])] = &[
    (
        "style.css",
        concat!(
            include_str!("assets/theme.css"),
            include_str!("../ui/style.css")
        )
        .as_bytes(),
    ),
    ("assets/doc.js", include_bytes!("../ui/assets/doc.js")),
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
    /// What checking the examples established, for the data files
    /// (#3318); `None` leaves the examples without facts.
    pub examples: Option<&'a Examples>,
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
#[derive(Clone)]
struct Entry {
    code: String,
    md_href: String,
    html_href: String,
    md: String,
    html: String,
    /// The row's anchor on a module page's HTML index: an item of the
    /// module keeps its old `#Name` there (`cli.doc.item-page.anchor`).
    anchor: Option<String>,
    /// The lifecycle marks of the item or module the row names.
    marks: Vec<items::Lifecycle>,
}

/// One item's HTML page (`cli.doc.item-page`): its name, kind group, the
/// content and the outline of its members.
struct ItemPage {
    name: String,
    kind: &'static str,
    html: String,
    outline: String,
    /// The labels of its lifecycle marks, beside its title.
    marks: String,
}

/// The two forms of one page, built together.
#[derive(Default)]
struct Page {
    md: String,
    html: String,
    /// Anchors and Markdown byte ranges for named lookup. Record a
    /// type's range after its methods and each method's before impls.
    sections: Vec<(String, std::ops::Range<usize>)>,
    intro: String,
    /// The module's lifecycle marks.
    marks: Vec<items::Lifecycle>,
    outline: String,
    /// The level of the heading the next documentation text sits under;
    /// 0 before any, for the module's own documentation under its title.
    level: usize,
    /// The HTML pages of the module's items, in page order.
    items: Vec<ItemPage>,
}

/// An item's sidebar group and its badge, from its signature's keyword.
/// A std section for an `impl` on a built-in type, as `impl string`, is a
/// `builtin` (`cli.doc.item-page`).
fn kind_of(signature: &str) -> (&'static str, &'static str) {
    if signature.starts_with("impl") {
        return ("builtin", "builtin");
    }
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
    fn md_heading(&mut self, level: usize, anchor: &str) -> usize {
        let id = markup::escape(anchor);
        let _ = writeln!(self.md, "<a id=\"{id}\"></a>");
        let start = self.md.len();
        self.level = level;
        let _ = writeln!(self.md, "{} `{anchor}`\n", "#".repeat(level));
        start
    }
    fn text(&mut self, md: &str) {
        if !md.trim().is_empty() {
            let _ = writeln!(
                self.md,
                "{}\n",
                markup::nest_headings(&markup::unmark(md), self.level.max(1))
            );
        }
    }
    fn section(&mut self, level: usize, s: &Section, cx: &Cx<'_, '_>) -> usize {
        // A member with no text of its own (a trait's undocumented associated
        // type) is one heading line, as a method is.
        let compact = s.method || (level > 2 && s.doc.is_empty());
        let start = if compact {
            self.level = level;
            self.md.len()
        } else {
            self.md_heading(level, &s.anchor)
        };
        let sig = &s.signature;
        let (md, links) = linked(sig, cx);
        // Interface annotations stand above the declaration, as written,
        // their names linked as a signature's types are (`cli.doc.annotations`).
        let notes: Vec<_> = s.annotations.iter().map(|n| linked(n, cx)).collect();
        let note_links = notes.iter().any(|(_, l)| *l);
        let mut html_notes = String::new();
        let mut plain_notes = String::new();
        for ((html, _), note) in notes.iter().zip(&s.annotations) {
            let _ = writeln!(html_notes, "{html}");
            let _ = writeln!(plain_notes, "{}", note.text);
        }
        if compact {
            if note_links {
                let _ = writeln!(
                    self.md,
                    "<pre><code class=\"language-hd\">{}</code></pre>\n",
                    html_notes.trim_end()
                );
            } else if !plain_notes.is_empty() {
                let _ = writeln!(self.md, "```hd\n{plain_notes}```\n");
            }
            let _ = writeln!(
                self.md,
                "<h3 id=\"{}\"><code>{md}</code></h3>\n",
                markup::escape(&s.anchor)
            );
        } else if links || note_links {
            let _ = writeln!(
                self.md,
                "<pre><code class=\"language-hd\">{html_notes}{md}</code></pre>\n"
            );
        } else {
            let _ = writeln!(self.md, "```hd\n{plain_notes}{}\n```\n", sig.text);
        }
        self.mark_lines(&s.marks, cx);
        self.text(&cx.both(&with_examples(&s.doc)).0);
        // A fact type's `@annotate` line follows its text, under its own
        // label, not above the declaration (`cli.doc.annotations.fact`).
        if let Some(fact) = &s.fact {
            let (line, links) = linked(fact, cx);
            let _ = writeln!(self.md, "**Fact type.**\n");
            if links {
                let _ = writeln!(
                    self.md,
                    "<pre><code class=\"language-hd\">{line}</code></pre>\n"
                );
            } else {
                let _ = writeln!(self.md, "```hd\n{}\n```\n", fact.text);
            }
            self.text(&cx.both(&items::fact_note(fact, sig)).0);
        }
        start
    }
    /// One line for each lifecycle mark, with its message
    /// (`cli.doc.lifecycle`).
    fn mark_lines(&mut self, marks: &[items::Lifecycle], cx: &Cx<'_, '_>) {
        write_marks(&mut self.md, marks, |message| cx.both(message).0);
    }
    /// The module's index of items by kind (`cli.doc.page.index`). The
    /// Markdown page lists the re-exports `re`, whose declarations are on
    /// other pages, after its item sections. The HTML page lists the
    /// module's own items `own`, each linked to its page, then `re`.
    /// cost: bucket each entry once; the fixed list of kinds orders both.
    fn index(&mut self, own: Vec<(&'static str, Entry)>, re: Vec<(&'static str, Entry)>) {
        let mut md = HashMap::<_, Vec<Entry>>::default();
        let mut all = HashMap::<_, Vec<Entry>>::default();
        for (kind, row) in own {
            all.entry(kind).or_default().push(row);
        }
        for (kind, row) in re {
            all.entry(kind).or_default().push(row.clone());
            md.entry(kind).or_default().push(row);
        }
        for (kind, title) in [("item", "Re-exports"), ("module", "Modules")]
            .into_iter()
            .chain(pages::GROUPS)
        {
            if let Some(rows) = md.get(kind) {
                let _ = writeln!(self.md, "## {title}\n");
                self.links_md(rows);
            }
        }
        pages::directory(self, &mut all, false);
    }
    /// A Markdown list of links to items and modules, each with its summary.
    fn links_md(&mut self, entries: &[Entry]) {
        for e in entries {
            let tail = if e.md.is_empty() {
                String::new()
            } else {
                format!(": {}", e.md)
            };
            // An entry with no page to link to shows as code.
            if e.md_href.is_empty() {
                let _ = writeln!(self.md, "- `{}`{tail}", e.code);
            } else {
                let _ = writeln!(self.md, "- [`{}`]({}){tail}", e.code, e.md_href);
            }
        }
        self.md.push('\n');
    }
}

/// What a module page is built against.
struct Cx<'a, 'b> {
    /// The links of the package; `None` copies link text unchanged.
    links: Option<&'a Links<'b>>,
    module: String,
    /// The directory the text is read from, and the page it is on.
    dir: String,
    here: Option<String>,
    /// The HTML item page being written, as its directory and stem: the
    /// HTML links of its text resolve from there (`cli.doc.item-page`).
    item: Option<(String, String)>,
    /// Where the code blocks the HTML pages show are recorded, for their
    /// data files (#3318); `None` records nothing.
    facts: Option<&'a std::cell::RefCell<data::Shown>>,
}

impl Cx<'_, '_> {
    /// Records a code block an item page shows, its names resolving in
    /// the page's module, for the page's data file.
    fn shown(&self, text: &str, generics: &[String]) {
        if self.item.is_some()
            && let Some(f) = self.facts
        {
            f.borrow_mut().block(text, &self.module, generics);
        }
    }

    fn site(&self, ext: &'static str) -> Site<'_> {
        let (dir, here) = match &self.item {
            Some((dir, stem)) if ext == "html" => (dir.as_str(), Some(stem.as_str())),
            _ => (self.dir.as_str(), self.here.as_deref()),
        };
        Site {
            module: &self.module,
            dir,
            here,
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
    facts: Option<&std::cell::RefCell<data::Shown>>,
) -> (Page, String) {
    let parse = hd_syntax::parse(m.text.as_bytes());
    let mut module_doc = hd_syntax::module_doc_text(m.text, &parse.tokens);
    let module_marks = items::lifecycle_marks(m.text, &parse, parse.tree.root());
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
            for block in &mut item.blocks {
                block.doc = expand(&block.doc);
            }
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
        here: in_place.then(|| stem.clone()),
        item: None,
        facts,
    };
    if let Some(f) = facts {
        let mut f = f.borrow_mut();
        f.page(&stem, &full, None);
        f.module(&full, &stem, summary(&module_doc), &module_marks);
    }
    let mut page = Page::default();
    let _ = writeln!(page.md, "# Module `{name}`\n");
    page.mark_lines(&module_marks, &cx);
    let (md, html) = cx.both(&with_examples(&module_doc));
    page.text(&md);
    page.intro = pages::marks::under_summary(
        &markup::prose(
            &markup::nest_headings(&html, 1),
            "",
            &mut page.outline,
            cx.facts,
        ),
        &pages::marks::notices(&module_marks, &full, &cx),
    );
    page.marks = module_marks;
    // cost: bucket each declaration once in source order. The same
    // fixed list of kinds orders both page formats and the outline.
    let mut groups = HashMap::<_, Vec<_>>::default();
    for (source, it) in &items {
        groups
            .entry(kind_of(&it.section.signature.text).0)
            .or_default()
            .push((source, it));
    }
    // The module page's HTML: its title and documentation, then the
    // index. Each item's HTML goes to its own page.

    let mut own = Vec::new();
    let mut pages_seen = hd_base::HashSet::default();
    for (source, it) in pages::GROUPS
        .into_iter()
        .flat_map(|(key, _)| groups.remove(key).unwrap_or_default())
    {
        let kind = kind_of(&it.section.signature.text).0;
        let item_stem = links::item_stem(&stem, kind, &it.section.anchor);
        // Mutually exclusive cfg arms can share a declaration and output path.
        if !pages_seen.insert(item_stem.clone()) {
            continue;
        }
        cx.module.clone_from(source);
        // The index row: the item's summary, linked from the module page.
        let (_, summary) = cx.both(&summary(&it.section.doc));
        let index_href = links::href(
            &stem,
            Some(&it.section.anchor),
            Some(kind),
            &cx.site("html"),
        );
        own.push((
            kind,
            Entry {
                code: it.section.anchor.clone(),
                md_href: String::new(),
                html_href: index_href,
                md: String::new(),
                html: summary,
                anchor: Some(it.section.anchor.clone()),
                marks: it.section.marks.clone(),
            },
        ));
        if let Some(f) = facts {
            let id = format!("{full}.{}", it.section.anchor);
            let self_ty = data::self_type(kind, &it.section.anchor, &it.section.signature.text);
            let mut f = f.borrow_mut();
            f.page(&item_stem, &id, self_ty);
            f.item(&full, source, &item_stem, kind, it);
        }
        cx.item = Some((links::item_dir(&stem).to_owned(), item_stem));
        let start = page.section(2, &it.section, &cx);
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
        let mut block = None;
        for member in &it.members {
            if member.block != block {
                block = member.block;
                if let Some(head) = block.and_then(|b| it.blocks.get(b))
                    && head.text != it.section.signature.text
                {
                    let _ = writeln!(page.md, "`{}`\n", head.text);
                }
            }
            let at = page.section(3, member, &cx);
            page.sections
                .push((member.anchor.clone(), at..page.md.len()));
        }
        for (head, _) in &heads {
            let _ = writeln!(page.md, "- {}", head.line());
        }
        if !heads.is_empty() {
            page.md.push('\n');
        }
        page.sections
            .push((it.section.anchor.clone(), start..page.md.len()));
        if in_place {
            page.items.push(pages::item(it, kind, &heads, &cx));
        }
        cx.item = None;
    }
    cx.module.clone_from(&full);
    // The index: the module's items, then the re-exports whose
    // declarations are on other pages, without repeating its own items.
    page.index(own, reexports(p, ex, &cx, &full));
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
    for (code, path, summary, marks) in ex.modules(full) {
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
                md_href: links::href(&stem, None, None, &cx.site("md")),
                html_href: links::href(&stem, None, None, &cx.site("html")),
                anchor: None,
                marks,
            },
        ));
    }
    for (public, module, name, found) in ex.items(full) {
        let own = found && (module == p.root || module.starts_with(&below));
        let summary = ex.summary(&module, &name);
        let kind = summary
            .as_ref()
            .map(|(badge, _)| *badge)
            .filter(|badge| *badge != "item");
        let (md_href, html_href) = if own {
            let (home, anchor) = match ex.home(&module, &name) {
                Some((at, alias)) if at == full && *alias == public => continue,
                Some((at, alias)) => (at, alias),
                None => (&module, &name),
            };
            let stem = page_stem(home.strip_prefix(&below).unwrap_or(""));
            let href = |ext| links::href(&stem, Some(anchor), kind, &cx.site(ext));
            (href("md"), href("html"))
        } else {
            // A std item, by the path the reference documents it under.
            let link = ex
                .reference(full, &public)
                .or_else(|| ex.reference(&module, &name));
            let link = link.unwrap_or_default();
            (link.clone(), link)
        };
        let marks = ex.marks(&module, &name);
        let (kind, md, html) = if let Some((kind, summary)) = summary {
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
                anchor: None,
                marks,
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
    /// (`cli.doc.link.broken.lint`). The pages are complete all the same.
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

/// What every HTML page's top bar shows (`cli.doc.top-bar`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Bar<'a> {
    /// `--site-nav`: the site's own links, which replace the bar's
    /// (`cli.doc.site-nav`).
    pub site_nav: Option<&'a str>,
    /// The package's version, from its release tags (`cli.doc.top-bar.version`).
    pub version: Option<&'a str>,
    /// The web address of `[package] repository`
    /// (`cli.manifest.repository`).
    pub repository: Option<&'a str>,
    /// `[[doc.link]]`: each label and web address, in order
    /// (`cli.manifest.doc-link`).
    pub links: &'a [(String, String)],
}

/// Every output file of `hd doc` (`cli.doc.files`): each module's pages,
/// each item's HTML page, the entry page, `llms.txt` and `llms-full.txt`.
/// `bar` is what each HTML page's top bar shows.
#[must_use]
pub fn render(p: &Package<'_>, bar: &Bar<'_>) -> Rendered {
    let impl_lines = impls::impl_lines(p.root, p.ifaces);
    let mut all = Links::new(p);
    all.index_impls(&impl_lines);
    let ex = all.exports();
    let links = (!p.scopes.is_empty()).then_some(&all);
    // The code blocks the HTML pages show, for their data files (#3318).
    let shown = std::cell::RefCell::new(data::Shown::default());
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
    let mut nav: Vec<(String, String)> = modules
        .iter()
        .map(|m| (shown_name(m.path).to_owned(), page_stem(m.path)))
        .collect();
    nav.sort_stable_by(|a, b| a.0.split('.').cmp(b.0.split('.')));
    for m in &modules {
        let (page, sum) = module_page(
            m,
            p,
            ex,
            &impl_lines,
            links,
            true,
            false,
            links.map(|_| &shown),
        );
        let stem = page_stem(m.path);
        let name = shown_name(m.path);
        let module = module_path(p, m.path);
        // Count full item headings, independently of the links and summary
        // rows. A re-export can point to a page later in the index.
        for row in &page.items {
            *definitions
                .entry((module.clone(), row.name.clone()))
                .or_insert(0usize) += 1;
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
                anchor: None,
                marks: page.marks.clone(),
            });
        }
        if !full.is_empty() {
            full.push('\n');
        }
        // The pages of `llms-full.txt` are read from the output directory.
        full.push_str(
            &module_page(m, p, ex, &impl_lines, links, false, false, None)
                .0
                .md,
        );
        let title = format!("Module {name} - {}", p.name);
        files.push(DocFile {
            path: format!("{stem}.md"),
            text: page.md,
        });
        files.push(DocFile {
            path: format!("{stem}.html"),
            text: pages::page(
                &pages::Shell {
                    title: &title,
                    package: p.name,
                    modules: &nav,
                    here: Some(&stem),
                    path: &stem,
                    outline: &page.outline,
                    intro: &page.intro,
                    marks: &pages::marks::labels(&page.marks),
                    kind: None,
                    bar,
                },
                &page.html,
            ),
        });
        for item in &page.items {
            let path = links::item_stem(&stem, item.kind, &item.name);
            files.push(DocFile {
                text: pages::page(
                    &pages::Shell {
                        title: &format!("{} in {name} - {}", item.name, p.name),
                        package: p.name,
                        modules: &nav,
                        here: Some(&stem),
                        path: &path,
                        outline: &item.outline,
                        intro: "",
                        marks: &item.marks,
                        kind: Some(item.kind),
                        bar,
                    },
                    &item.html,
                ),
                path: format!("{path}.html"),
            });
        }
    }
    let _ = writeln!(index.md, "# {}\n", p.name);
    if let Some(root) = modules.iter().find(|m| m.path.is_empty()) {
        let parse = hd_syntax::parse(root.text.as_bytes());
        let mut doc = hd_syntax::module_doc_text(root.text, &parse.tokens);
        if let Some(expand) = if p.root == "std" {
            p.std_documentation
        } else {
            p.documentation
        } {
            doc = expand(&doc);
        }
        if let Some(l) = links {
            doc = from_root(l, &doc, p.root, "html");
        }
        index.intro = markup::prose(
            &markup::nest_headings(&with_examples(&doc), 1),
            "",
            &mut String::new(),
            None,
        );
    }
    index.links_md(&entries);
    let mut groups = HashMap::default();
    groups.insert("module", entries);
    pages::directory(&mut index, &mut groups, true);
    files.push(DocFile {
        path: "index.md".to_owned(),
        text: index.md,
    });
    files.push(DocFile {
        path: "index.html".to_owned(),
        text: pages::page(
            &pages::Shell {
                title: p.name,
                package: p.name,
                modules: &nav,
                here: None,
                path: "index",
                outline: "",
                intro: &index.intro,
                marks: "",
                kind: None,
                bar,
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
    if let Some(l) = links {
        files.extend(data::files(shown.into_inner(), l, p.examples));
    }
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

pub use entry::{ItemEntry, entry_at, module_notices};

fn write_marks(out: &mut String, marks: &[items::Lifecycle], render: impl Fn(&str) -> String) {
    for m in marks {
        match &m.message {
            Some(message) => {
                let message = render(message);
                let _ = writeln!(out, "**{}:** {message}\n", m.title());
            }
            None => {
                let _ = writeln!(out, "**{}.**\n", m.title());
            }
        }
    }
}
use lookup::rank;

#[cfg(test)]
mod tests;

/// `sig`'s text as escaped HTML with each type name that resolves in the
/// page's scope linked (`cli.doc.signature.format`), and whether one did.
fn linked(sig: &items::Signature, cx: &Cx<'_, '_>) -> (String, bool) {
    let mut md = String::new();
    let mut at = 0;
    for range in &sig.types {
        let path = &sig.text[range.clone()];
        if let Some((href, _)) = cx
            .links
            .and_then(|l| l.signature(path, &cx.site("md"), &cx.site("html")))
        {
            let _ = write!(
                md,
                "{}<a href=\"{}\">{}</a>",
                markup::escape(&sig.text[at..range.start]),
                markup::escape(&href),
                markup::escape(path)
            );
            at = range.end;
        }
    }
    md.push_str(&markup::escape(&sig.text[at..]));
    (md, at > 0)
}
