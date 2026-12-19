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

    pub fn render(&self, out: &mut String, head: &str, members: usize) {
        if self.count == 0 {
            let _ = writeln!(
                out,
                "<pre class=\"code sig\"><code class=\"language-hd\">{head}</code></pre>"
            );
            return;
        }
        let open = if members > 5 { "" } else { " open" };
        let noun = if self.count == 1 { "method" } else { "methods" };
        let _ = writeln!(
            out,
            "<div class=\"trait-sig\"><pre><code class=\"language-hd\">{head}</code></pre>"
        );
        let _ = writeln!(
            out,
            "<details{open}><summary><span class=\"show\">Show</span><span class=\"hide\">Hide</span> {} {noun}</summary>",
            self.count
        );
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
        out.push_str("</details></div>\n");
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

/// Block Markdown of a documentation text.
pub(crate) fn blocks(md: &str) -> String {
    let mut out = String::new();
    let mut para: Vec<&str> = Vec::new();
    let mut list: Vec<&str> = Vec::new();
    let flush = |out: &mut String, para: &mut Vec<&str>, list: &mut Vec<&str>| {
        if !para.is_empty() {
            // Keep the canonical spec citation in standalone docs. The
            // site's layout hides these footers, but preserves prose links.
            let footer = para
                .last()
                .filter(|line| {
                    let Some(text) = line
                        .strip_prefix("See ")
                        .filter(|text| text.starts_with('['))
                    else {
                        return false;
                    };
                    link(text).is_some_and(|(label, url, len)| {
                        &text[len..] == "."
                            && url.contains("/spec/")
                            && url.split_once("#r-").is_some_and(|(_, rule)| rule == label)
                    })
                })
                .copied();
            if footer.is_some() {
                para.pop();
            }
            let _ = write!(out, "<p>{}", inline(&para.join("\n")));
            if let Some(line) = footer {
                let _ = write!(out, "\n<span class=\"rule-footer\">{}</span>", inline(line));
            }
            out.push_str("</p>\n");
            para.clear();
        }
        if !list.is_empty() {
            out.push_str("<ul>\n");
            for item in list.iter() {
                let _ = writeln!(out, "<li>{}</li>", inline(item));
            }
            out.push_str("</ul>\n");
            list.clear();
        }
    };
    let mut lines = md.lines();
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if let Some(info) = t.strip_prefix("```") {
            flush(&mut out, &mut para, &mut list);
            let mut code = String::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    break;
                }
                code.push_str(l);
                code.push('\n');
            }
            let code = code.strip_suffix('\n').unwrap_or(&code);
            out.push_str(&code_block(code, info.split_whitespace().next(), "code"));
        } else if t.is_empty() {
            flush(&mut out, &mut para, &mut list);
        } else if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            if !para.is_empty() {
                flush(&mut out, &mut para, &mut list);
            }
            list.push(item);
        } else if let Some((level, text)) = heading(t) {
            flush(&mut out, &mut para, &mut list);
            let _ = writeln!(
                out,
                "<h{level} class=\"doc-heading\">{}</h{level}>",
                inline(text)
            );
        } else {
            if !list.is_empty() {
                flush(&mut out, &mut para, &mut list);
            }
            para.push(t);
        }
    }
    flush(&mut out, &mut para, &mut list);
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

pub(crate) fn method_tools(out: &mut String, owner: &str, count: usize) {
    let _ = writeln!(
        out,
        r#"<div class="method-tools"><h3>Methods <span>{count}</span></h3>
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
/// between, the current one, and the page's items by kind.
pub(crate) struct Shell<'a> {
    pub title: &'a str,
    pub package: &'a str,
    /// Each module's shown name and page stem.
    pub modules: &'a [(String, String)],
    /// This page's stem; `None` for the entry page.
    pub here: Option<&'a str>,
    /// This page's items: kind and anchor, in page order.
    pub toc: &'a [Outline],
}

/// The heading a kind of item is listed under, in sidebar order.
pub(crate) const GROUPS: [(&str, &str); 6] = [
    ("struct", "Structs"),
    ("enum", "Enums"),
    ("trait", "Traits"),
    ("type", "Type Aliases"),
    ("fn", "Functions"),
    ("let", "Constants"),
];

/// A whole page: a top bar, a sidebar of modules and of this page's items,
/// and `body`. The shared script enhances native links and disclosure controls.
pub(crate) fn page(shell: &Shell<'_>, body: &str) -> String {
    let up = shell.here.map_or(0, |h| h.matches('/').count());
    let root = "../".repeat(up);
    let mut side = String::new();
    side.push_str("<div class=\"side-title\">Modules</div>\n<ul class=\"side-list\">\n");
    for (name, stem) in shell.modules {
        let current = shell.here == Some(stem.as_str());
        let _ = writeln!(
            side,
            "<li><a href=\"{root}{}.html\"{}>{}</a></li>",
            escape(stem),
            if current {
                " class=\"current\" aria-current=\"page\""
            } else {
                ""
            },
            escape(name)
        );
    }
    side.push_str("</ul>\n");
    let mut outline = String::new();
    let mut first = true;
    for (kind, title) in GROUPS {
        Outline::group(&mut outline, shell.toc, kind, title, &mut first);
    }
    if shell.toc.iter().any(|row| row.kind == "module") {
        outline.push_str(
            "<ul class=\"outline-list\"><li><a href=\"#module-list\">Modules</a></li></ul>\n",
        );
    }
    let aside = if outline.is_empty() {
        String::new()
    } else {
        format!(
            "<aside class=\"outline toc std-outline\" aria-label=\"On this page\">\n\
<div class=\"outline-title\">On this page</div>\n{outline}</aside>\n"
        )
    };
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<meta name=\"color-scheme\" content=\"light dark\">\n\
<title>{title}</title>\n<link rel=\"stylesheet\" href=\"{root}fonts/fonts.css\">\n<link rel=\"stylesheet\" href=\"{root}static/doc.css\">\n</head>\n<body class=\"doc-page\">\n\
<header class=\"top\"><a class=\"brand\" href=\"{root}index.html\">{package}</a>\
<span class=\"top-note\">API reference</span><input hidden type=\"search\" placeholder=\"Search this page   /\" aria-label=\"Search this page\"><div hidden class=\"doc-results\"></div></header>\n\
<div class=\"layout\">\n<nav class=\"side\" aria-label=\"Modules\">\n{side}</nav>\n\
<main class=\"doc std-doc\">\n{body}</main>\n{aside}</div>\n<script src=\"{root}static/doc.js\"></script>\n</body>\n</html>\n",
        title = escape(shell.title),
        package = escape(shell.package),
    )
}

#[cfg(test)]
mod tests {
    use super::{blocks, inline, nest_headings};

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
}
