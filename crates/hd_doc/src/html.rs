//! The HTML pages: the same content as the Markdown pages under the same
//! anchors (`cli.doc.html.content`), in a template with local assets. Doc
//! text is rendered by a small subset of Markdown (paragraphs, fenced
//! blocks, headings, list items, code spans, links); anything else shows
//! as its text.

use std::fmt::Write as _;

/// Only the HTML declaration folds. Keep member anchors and full docs
/// outside the disclosure so direct links work even when closed.
#[derive(Default)]
pub(crate) struct TraitMethods {
    required: String,
    provided: String,
    count: usize,
}

impl TraitMethods {
    pub fn target<'a>(
        &'a mut self,
        member: super::items::TraitMember,
        head: &'a mut String,
    ) -> &'a mut String {
        use super::items::TraitMember;
        match member {
            TraitMember::Type => head,
            TraitMember::Required => {
                self.count += 1;
                &mut self.required
            }
            TraitMember::Provided => {
                self.count += 1;
                &mut self.provided
            }
        }
    }

    pub fn render(&self, out: &mut String, head: &str) {
        if self.count == 0 {
            let _ = writeln!(
                out,
                "<pre class=\"code sig\"><code class=\"language-hd\">{head}</code></pre>"
            );
            return;
        }
        let _ = writeln!(
            out,
            "<div class=\"trait-sig\"><pre><code class=\"language-hd\">{head}</code></pre>"
        );
        // Fewer than five methods show with no toggle; five to seven show
        // with a toggle; eight or more start hidden behind it.
        let folds = self.count >= 5;
        if folds {
            let open = if self.count >= 8 { "" } else { " open" };
            let _ = writeln!(
                out,
                "<details{open}><summary><span class=\"show\">Show</span><span class=\"hide\">Hide</span> {} methods</summary>",
                self.count
            );
        }
        for (label, code) in [
            ("Required methods", &self.required),
            ("Provided methods", &self.provided),
        ] {
            if !code.is_empty() {
                let _ = writeln!(
                    out,
                    "<pre><code class=\"language-hd\"><span class=\"hl-comment\">    # {label}</span>{code}</code></pre>"
                );
            }
        }
        if folds {
            out.push_str("</details>");
        }
        out.push_str("</div>\n");
    }
}

/// Escapes text for HTML content and attribute values.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Inline Markdown: code spans and `[text](target)` links; the rest is
/// escaped text.
pub(crate) fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['`', '[']) {
        out.push_str(&escape(&rest[..i]));
        rest = &rest[i..];
        if rest.starts_with('`') {
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let fence = &rest[..ticks];
            if let Some(end) = rest[ticks..].find(fence) {
                let code = rest[ticks..ticks + end].trim();
                let _ = write!(out, "<code>{}</code>", escape(code));
                rest = &rest[ticks + end + ticks..];
                continue;
            }
            out.push_str(&escape(fence));
            rest = &rest[ticks..];
            continue;
        }
        if let Some((label, target, used)) = link(rest) {
            let _ = write!(out, "<a href=\"{}\">{}</a>", escape(target), inline(label));
            rest = &rest[used..];
            continue;
        }
        out.push('[');
        rest = &rest[1..];
    }
    out.push_str(&escape(rest));
    out
}

/// `[label](target)` at the start of `text`: label, target, bytes used.
fn link(text: &str) -> Option<(&str, &str, usize)> {
    let close = text.find("](")?;
    let label = &text[1..close];
    if label.contains('[') || label.contains(']') {
        return None;
    }
    let after = &text[close + 2..];
    let end = after.find(')')?;
    let target = &after[..end];
    if target.contains(char::is_whitespace) {
        return None;
    }
    Some((label, target, close + 2 + end + 1))
}

/// Block Markdown of a documentation text, parsed by `pulldown_cmark`
/// (`cli.doc.markdown`): paragraphs, emphasis, lists, headings, links and
/// tables. Code blocks go through hd's highlighter, headings get the
/// documentation heading style, and raw HTML in the text shows as text.
/// cost: one parser pass over the text.
pub(crate) fn blocks(md: &str) -> String {
    use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut code: Option<(Option<String>, String)> = None;
    let mut events: Vec<Event<'_>> = Vec::new();
    for event in Parser::new_ext(md, options) {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().map(str::to_owned)
                    }
                    CodeBlockKind::Indented => None,
                };
                code = Some((lang, String::new()));
            }
            Event::Text(text) if code.is_some() => {
                if let Some((_, body)) = code.as_mut() {
                    body.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, body)) = code.take() {
                    let body = body.strip_suffix('\n').unwrap_or(&body);
                    let html = if lang.as_deref() == Some("hd") {
                        example(body)
                    } else {
                        code_block(body, lang.as_deref(), "code")
                    };
                    events.push(Event::Html(CowStr::from(html)));
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                events.push(Event::Html(CowStr::from(format!(
                    "<{level} class=\"doc-heading\">"
                ))));
            }
            Event::End(TagEnd::Heading(level)) => {
                events.push(Event::Html(CowStr::from(format!("</{level}>\n"))));
            }
            Event::Html(raw) | Event::InlineHtml(raw) => events.push(Event::Text(raw)),
            event => events.push(event),
        }
    }
    let mut out = String::with_capacity(md.len() * 3 / 2);
    pulldown_cmark::html::push_html(&mut out, events.into_iter());
    out
}

/// An `hd` example (`cli.doc.example.hidden`). Its `use` header and its
/// marked lines are hidden: the block shows the rest, without the blank
/// lines around it and dedented by its common indentation, and holds the
/// whole code, without markers, for the page's "Show all code" button.
/// An example with nothing to hide, or nothing left to show, shows whole.
/// cost: two passes over the lines.
pub(crate) fn example(code: &str) -> String {
    let lines = hd_project::example_lines(code);
    let full: Vec<&str> = lines.iter().map(|l| l.1).collect();
    let full = full.join("\n");
    let shown: Vec<&str> = lines.iter().filter(|l| !l.0).map(|l| l.1).collect();
    let first = shown.iter().position(|l| !l.trim().is_empty());
    let last = shown.iter().rposition(|l| !l.trim().is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        return code_block(&full, Some("hd"), "code");
    };
    if lines.iter().all(|l| !l.0) {
        return code_block(&full, Some("hd"), "code");
    }
    let shown = &shown[first..=last];
    let indent = shown
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let short: Vec<&str> = shown
        .iter()
        .map(|l| l.get(indent..).unwrap_or(""))
        .collect();
    format!(
        "<div class=\"example\">\n<pre class=\"code\"><code class=\"language-hd\">{}</code></pre>\n<pre class=\"code all-code\" hidden><code class=\"language-hd\">{}</code></pre>\n</div>\n",
        highlight(&short.join("\n")),
        highlight(&full)
    )
}

/// `md` with the hidden-line markers of its `hd` blocks removed: the
/// Markdown pages show each example whole (`cli.doc.example.hidden`).
/// cost: one pass over the lines.
pub(crate) fn unmark(md: &str) -> String {
    if !md.contains('\\') {
        return md.to_owned();
    }
    let mut out = String::with_capacity(md.len());
    // The indentation of the open fence and whether it is `hd`.
    let mut fence: Option<(usize, bool)> = None;
    for line in md.split_inclusive('\n') {
        let t = line.trim_start();
        let indent = line.len() - t.len();
        if let Some(info) = t.strip_prefix("```") {
            fence = match fence {
                Some(_) => None,
                None => Some((indent, info.trim() == "hd")),
            };
        } else if let Some((at, true)) = fence
            && let Some(code) = line.get(at..).and_then(hd_project::hidden_line)
        {
            out.push_str(&line[..at]);
            out.push_str(code);
            continue;
        }
        out.push_str(line);
    }
    out
}

/// `md` with each ATX heading outside code fences moved `by` levels
/// down, at most to level 6, so a documentation text's `# Examples` sits
/// under the heading of the item it documents.
/// cost: one pass over the lines.
pub(crate) fn nest_headings(md: &str, by: usize) -> String {
    let mut out = String::with_capacity(md.len() + 16);
    let mut fenced = false;
    for line in md.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("```") {
            fenced = !fenced;
        } else if !fenced && let Some((level, _)) = heading(t.trim_end()) {
            let indent = line.len() - t.len();
            out.push_str(&line[..indent]);
            out.push_str(&"#".repeat((level + by).min(6)));
            out.push_str(&t[level..]);
            continue;
        }
        out.push_str(line);
    }
    out
}

/// An ATX heading: its level and text.
fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.len() - line.trim_start_matches('#').len();
    let text = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then_some((level, text.trim()))
}

pub(crate) fn highlight(code: &str) -> String {
    let mut out = String::with_capacity(code.len() * 2);
    for (k, line) in code.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
        }
        let mut at = 0;
        for (lo, hi, c) in hd_syntax::highlight::spans(line) {
            if lo < at || hi <= lo {
                continue;
            }
            out.push_str(&escape(&line[at..lo]));
            let _ = write!(
                out,
                "<span class=\"hl-{}\">{}</span>",
                c.name(),
                escape(&line[lo..hi])
            );
            at = hi;
        }
        out.push_str(&escape(&line[at..]));
    }
    out
}

/// A code block; an `hd` block's tokens carry the website's `hl-`
/// classes (`hd_syntax::highlight`), one line at a time.
pub(crate) fn code_block(code: &str, lang: Option<&str>, class: &str) -> String {
    let body = if lang == Some("hd") {
        highlight(code)
    } else {
        escape(code)
    };
    let lang = lang.map_or_else(String::new, |l| {
        format!(" class=\"language-{}\"", escape(l))
    });
    format!("<pre class=\"{class}\"><code{lang}>{body}</code></pre>\n")
}

pub(crate) fn module_heading(out: &mut String, package: &str, module: Option<&str>) {
    let package = escape(package);
    let (label, title) = match module {
        Some(name) => ("Module", format!("<span>{package}.</span>{}", escape(name))),
        None => ("Package", package),
    };
    let _ = writeln!(
        out,
        r#"<header class="module-heading"><div class="module-label">{label}</div>
<h1>{title}</h1></header>"#
    );
}

/// The title of an item's page (`cli.doc.item-page`): its kind, and its
/// path with the module part linked to the module's page at `module_href`.
pub(crate) fn item_heading(
    out: &mut String,
    kind: &str,
    name: &str,
    module: &str,
    module_href: &str,
) {
    let label = match kind {
        "struct" => "Struct",
        "enum" => "Enum",
        "trait" => "Trait",
        "type" => "Type alias",
        "fn" => "Function",
        "builtin" => "Built-in type",
        _ => "Constant",
    };
    let id = escape(name);
    let _ = writeln!(
        out,
        r#"<header class="module-heading item-heading"><div class="module-label">{label}</div>
<h1 id="{id}"><a class="module-path" href="{}">{}.</a>{id}</h1></header>"#,
        escape(module_href),
        escape(module),
    );
}

/// An item page's outline: each group's title and its links, as anchor
/// and label. Empty groups are left out.
pub(crate) fn item_outline(groups: &[(&str, Vec<(String, String)>)]) -> String {
    let mut out = String::new();
    for (title, rows) in groups {
        if rows.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "<div class=\"outline-group\">{title}</div>\n<ul class=\"outline-list\">"
        );
        for (id, label) in rows {
            out.push_str("<li>");
            Outline::link(&mut out, id, label);
            out.push_str("</li>\n");
        }
        out.push_str("</ul>\n");
    }
    out
}

/// A module page's outline: its items by kind, then its submodules
/// (`cli.doc.outline.modules`).
pub(crate) fn module_outline(toc: &[Outline]) -> String {
    let mut outline = String::new();
    let mut first = true;
    for (kind, title) in GROUPS {
        Outline::group(&mut outline, toc, kind, title, &mut first);
    }
    if toc.iter().any(|row| row.kind == "module") {
        outline.push_str(
            "<ul class=\"outline-list\"><li><a href=\"#module-list\">Modules</a></li></ul>\n",
        );
    }
    outline
}

pub(crate) fn method_tools(out: &mut String, owner: &str, count: usize) {
    let _ = writeln!(
        out,
        r#"<div class="method-tools"><h3>Implementations <span>{count}</span></h3>
<input hidden type="search" placeholder="Filter methods" aria-label="Filter methods of {}"></div>
<p class="no-methods" role="status" hidden>No matching methods</p>"#,
        escape(owner)
    );
}

pub(crate) fn method_name(id: &str) -> &str {
    id.split_once('.').map_or(id, |(_, name)| name)
}

#[derive(Default)]
pub(crate) struct Outline {
    pub kind: &'static str,
    pub anchor: String,
    /// Where the row links to: the item's page, else `#anchor`.
    pub href: Option<String>,
    pub methods: Vec<String>,
    pub returns: hd_base::HashSet<String>,
}

impl Outline {
    pub fn new(kind: &'static str, anchor: &str) -> Self {
        Self {
            kind,
            anchor: anchor.to_owned(),
            ..Self::default()
        }
    }

    fn link(out: &mut String, id: &str, name: &str) {
        let _ = write!(out, "<a href=\"#{}\">{}</a>", escape(id), escape(name));
    }

    fn start(&self, out: &mut String, open: bool) {
        if let Some(href) = &self.href {
            let _ = write!(
                out,
                "<a href=\"{}\">{}</a>",
                escape(href),
                escape(&self.anchor)
            );
            return;
        }
        if self.methods.is_empty() {
            Self::link(out, &self.anchor, &self.anchor);
            return;
        }
        let attr = if open { " open" } else { "" };
        let _ = write!(out, "<details class=\"outline-type\"{attr}><summary>");
        Self::link(out, &self.anchor, &self.anchor);
        out.push_str("</summary>");
        for (i, id) in self.methods.iter().enumerate() {
            if i == 5 {
                let _ = write!(
                    out,
                    r#"<details class="all-methods"><summary><span>All {} methods</span><span>Show fewer</span></summary>"#,
                    self.methods.len()
                );
            }
            Self::link(out, id, method_name(id));
        }
        if self.methods.len() > 5 {
            out.push_str("</details>");
        }
    }

    fn end(&self, out: &mut String) {
        if !self.methods.is_empty() {
            out.push_str("</details>");
        }
    }

    // cost: one pass in declaration order per fixed kind. Consume each
    // adjacent companion once. IntoIter is an associated type, so its
    // name can occur without a direct method result link.
    fn group(out: &mut String, rows: &[Self], kind: &str, title: &str, first: &mut bool) {
        let mut items = rows.iter().filter(|row| row.kind == kind).peekable();
        if items.peek().is_none() {
            return;
        }
        let _ = writeln!(
            out,
            "<div class=\"outline-group\">{title}</div>\n<ul class=\"outline-list\">"
        );
        while let Some(row) = items.next() {
            out.push_str("<li>");
            row.start(out, *first);
            if !row.methods.is_empty() {
                *first = false;
                let mut related = false;
                while let Some(child) = items.next_if(|next| {
                    next.methods.len() <= 1
                        && (row.returns.contains(&next.anchor)
                            || next.anchor.strip_suffix("IntoIter") == Some(row.anchor.as_str()))
                }) {
                    if !related {
                        out.push_str("<div class=\"related\">");
                        related = true;
                    }
                    child.start(out, false);
                    child.end(out);
                }
                if related {
                    out.push_str("</div>");
                }
            }
            row.end(out);
            out.push_str("</li>\n");
        }
        out.push_str("</ul>\n");
    }
}

/// What a page shows around its content: the package, the modules to move
/// between, the current one, and the page's outline.
pub(crate) struct Shell<'a> {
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
    /// `--site-nav`: the site's navigation for the top bar
    /// (`cli.doc.site-nav`).
    pub site_nav: Option<&'a str>,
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

/// The sidebar's modules as a tree (`archive` above `tar` and `zip`).
/// `mods` is sorted by path segments, so each module's children follow it.
/// A module with children is a disclosure, open when it holds this page;
/// a path with no page of its own shows its name without a link.
fn module_tree(
    out: &mut String,
    mods: &[(Vec<&str>, &str)],
    depth: usize,
    here: Option<&str>,
    root: &str,
) {
    let mut i = 0;
    while i < mods.len() {
        let head = mods[i].0[depth];
        let end = i + mods[i..]
            .iter()
            .take_while(|m| m.0.get(depth) == Some(&head))
            .count();
        let group = &mods[i..end];
        i = end;
        let link = match group.iter().find(|m| m.0.len() == depth + 1) {
            Some((_, stem)) => {
                let current = here == Some(*stem);
                format!(
                    "<a href=\"{root}{}.html\"{}>{}</a>",
                    escape(stem),
                    if current {
                        " class=\"current\" aria-current=\"page\""
                    } else {
                        ""
                    },
                    escape(head)
                )
            }
            None => format!("<span>{}</span>", escape(head)),
        };
        let kids: Vec<(Vec<&str>, &str)> = group
            .iter()
            .filter(|m| m.0.len() > depth + 1)
            .cloned()
            .collect();
        if kids.is_empty() {
            let _ = writeln!(out, "<li>{link}</li>");
            continue;
        }
        let open = if group.iter().any(|m| here == Some(m.1)) {
            " open"
        } else {
            ""
        };
        let _ = writeln!(out, "<li><details{open}><summary>{link}</summary><ul>");
        module_tree(out, &kids, depth + 1, here, root);
        out.push_str("</ul></details></li>\n");
    }
}

/// A whole page: a top bar, a sidebar of modules, the page's outline,
/// and `body`. The shared script enhances native links and disclosure controls.
pub(crate) fn page(shell: &Shell<'_>, body: &str) -> String {
    let up = shell.path.matches('/').count();
    let root = "../".repeat(up);
    let mut side = String::new();
    side.push_str("<div class=\"side-title\">Modules</div>\n<ul class=\"side-list\">\n");
    // cost: one sort of the module names, then one visit per module.
    let mut mods: Vec<(Vec<&str>, &str)> = shell
        .modules
        .iter()
        .map(|(name, stem)| (name.split('.').collect(), stem.as_str()))
        .collect();
    hd_base::SliceSort::sort_stable(&mut mods[..]);
    module_tree(&mut side, &mods, 0, shell.here, &root);
    side.push_str("</ul>\n");
    let aside = if shell.outline.is_empty() {
        String::new()
    } else {
        format!(
            "<aside class=\"outline toc std-outline\" aria-label=\"On this page\">\n\
<div class=\"outline-title\">On this page</div>\n{}</aside>\n",
            shell.outline
        )
    };
    let nav = shell.site_nav.unwrap_or("");
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<meta name=\"color-scheme\" content=\"light dark\">\n\
<title>{title}</title>\n\
<link rel=\"stylesheet\" href=\"{root}fonts/fonts.css\">\n<link rel=\"stylesheet\" href=\"{root}static/doc.css\">\n</head>\n<body class=\"doc-page\">\n\
<header class=\"top\">{nav}<a class=\"brand\" href=\"{root}index.html\">{package}</a>\
<span class=\"top-note\">API reference</span><input hidden type=\"search\" placeholder=\"Search this page   /\" aria-label=\"Search this page\"><div hidden class=\"doc-results\"></div>\
<button class=\"theme-toggle\" type=\"button\" hidden aria-label=\"Toggle dark theme\" title=\"Toggle dark theme\">{THEME_ICON}</button></header>\n\
<div class=\"layout\">\n<nav class=\"side\" aria-label=\"Modules\">\n{side}</nav>\n\
<main class=\"doc std-doc\">\n{body}</main>\n{aside}</div>\n<script src=\"{root}static/doc.js\"></script>\n</body>\n</html>\n",
        title = escape(shell.title),
        package = escape(shell.package),
    )
}

/// The theme toggle's icon: a sun in the dark theme, a moon in the light.
const THEME_ICON: &str = r#"<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path class="icon-sun" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M12 3v2m0 14v2M3 12h2m14 0h2M5.6 5.6l1.4 1.4m10 10 1.4 1.4M5.6 18.4 7 17M17 7l1.4-1.4M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0z"/><path class="icon-moon" fill="currentColor" d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/></svg>"#;

#[cfg(test)]
mod tests {
    use super::{blocks, example, inline, nest_headings, unmark};

    #[test]
    fn subset() {
        assert_eq!(
            inline("a `x < y` [b](c.md) [`d`]"),
            "a <code>x &lt; y</code> <a href=\"c.md\">b</a> [<code>d</code>]"
        );
        assert_eq!(
            blocks("One\ntwo.\n\n- a\n- b\n\n```hd\nf(1)\n```"),
            "<p>One\ntwo.</p>\n<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n<pre class=\"code\"><code class=\"language-hd\"><span class=\"hl-function\">f</span>(<span class=\"hl-number\">1</span>)</code></pre>\n"
        );
    }

    #[test]
    fn documentation_headings_nest_under_their_item() {
        let doc = "Reads.\n\n# Errors\n\n```hd\n# a comment, not a heading\n```\n\n##### Deep";
        let nested = nest_headings(doc, 2);
        assert_eq!(
            nested,
            "Reads.\n\n### Errors\n\n```hd\n# a comment, not a heading\n```\n\n###### Deep"
        );
        assert!(
            blocks(&nested).contains("<h3 class=\"doc-heading\">Errors</h3>"),
            "{}",
            blocks(&nested)
        );
        assert_eq!(
            nest_headings("#hashtag and # not a heading", 1),
            "#hashtag and # not a heading"
        );
    }

    /// The two parts of an example: what it shows, and the whole code
    /// behind Show all code, as plain text.
    fn parts(code: &str) -> Vec<String> {
        let html = example(code);
        html.split("<code class=\"language-hd\">")
            .skip(1)
            .map(|part| {
                let code = part.split("</code>").next().unwrap_or("");
                let mut text = String::new();
                let mut tag = false;
                for c in code.chars() {
                    match c {
                        '<' => tag = true,
                        '>' => tag = false,
                        _ if !tag => text.push(c),
                        _ => {}
                    }
                }
                text.replace("&gt;", ">")
                    .replace("&lt;", "<")
                    .replace("&quot;", "\"")
            })
            .collect()
    }

    /// A fixture's text without the final newline its file ends with.
    fn text(file: &str) -> &str {
        file.strip_suffix('\n').unwrap_or(file)
    }

    #[test]
    fn an_example_hides_its_use_header_with_no_marker() {
        let code = text(include_str!("../tests/fixtures/example/use_header.hd"));
        assert_eq!(
            parts(code),
            [
                text(include_str!(
                    "../tests/fixtures/example/use_header.shown.hd"
                )),
                code
            ]
        );
        assert!(example(code).contains("<pre class=\"code all-code\" hidden>"));
    }

    #[test]
    fn an_example_hides_its_marked_lines_and_dedents_the_rest() {
        let code = text(include_str!("../tests/fixtures/example/marked.hd"));
        // The last marked line is empty, so the whole code ends with a newline.
        assert_eq!(
            parts(code),
            [
                "fn shown() -> i32: 1",
                include_str!("../tests/fixtures/example/marked.all.hd")
            ]
        );
        // The shown lines lose their common indentation.
        assert_eq!(
            parts(text(include_str!("../tests/fixtures/example/indented.hd")))[0],
            text(include_str!("../tests/fixtures/example/plain.hd"))
        );
    }

    #[test]
    fn an_example_with_nothing_hidden_or_nothing_else_shows_whole() {
        for code in [
            include_str!("../tests/fixtures/example/plain.hd"),
            include_str!("../tests/fixtures/example/only_setup.hd"),
        ] {
            let html = example(text(code));
            assert!(!html.contains("all-code"), "{html}");
            assert!(!html.contains('\\'), "{html}");
        }
    }

    #[test]
    fn markdown_shows_each_example_whole_without_markers() {
        assert_eq!(
            unmark(include_str!("../tests/fixtures/example/unmark.md")),
            include_str!("../tests/fixtures/example/unmark.want.md")
        );
    }
}
