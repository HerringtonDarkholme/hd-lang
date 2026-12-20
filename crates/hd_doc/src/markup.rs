//! Markdown, code examples and syntax highlighting shared with previews.
use std::fmt::Write as _;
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
    inline_text(text, true)
}
pub(super) fn summary_html(text: &str) -> String {
    inline_text(text, false)
}
fn inline_text(text: &str, links: bool) -> String {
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
            if links {
                let _ = write!(out, "<a href=\"{}\">{}</a>", escape(target), inline(label));
            } else {
                out.push_str(&inline(label));
            }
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
#[cfg(test)]
fn blocks(md: &str) -> String {
    prose(md, "", &mut String::new(), None)
}

/// `md` as HTML. Each heading gets an id under `prefix` and, without a
/// prefix, an `outline` entry; each `hd` example is recorded in `shown`
/// for the page's data file.
pub(super) fn prose(
    md: &str,
    prefix: &str,
    outline: &mut String,
    shown: Option<&std::cell::RefCell<crate::data::Shown>>,
) -> String {
    use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};
    let mut ids = hd_base::HashMap::<String, usize>::default();
    let mut start = 0;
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
                        if let Some(shown) = shown {
                            shown.borrow_mut().example(body);
                        }
                        example(body)
                    } else {
                        code_block(body, lang.as_deref(), "code")
                    };
                    events.push(Event::Html(CowStr::from(html)));
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                start = events.len();
                events.push(Event::Html(CowStr::from(format!("<{level}>"))));
            }
            Event::End(TagEnd::Heading(level)) => {
                let title: String = events[start + 1..]
                    .iter()
                    .filter_map(|e| match e {
                        Event::Text(t) | Event::Code(t) => Some(t.as_ref()),
                        _ => None,
                    })
                    .collect();
                let mut id = format!("{prefix}doc-{}", crate::pages::slug(&title));
                let count = ids.entry(id.clone()).or_default();
                *count += 1;
                if *count > 1 {
                    let _ = write!(id, ".{count}");
                }
                events[start] = Event::Html(CowStr::from(format!("<{level} id=\"{id}\">")));
                events.push(Event::Html(CowStr::from(format!("<a class=\"ref\" href=\"#{id}\" aria-label=\"Link to this section\">#</a></{level}>\n"))));
                if prefix.is_empty() {
                    let _ = write!(outline, "<a href=\"#{id}\">{}</a>", escape(&title));
                }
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
        return view!("example", short = highlight(&full), more = "");
    };
    if lines.iter().all(|l| !l.0) {
        return view!("example", short = highlight(&full), more = "");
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
    view!(
        "example",
        short = highlight(&short.join("\n")),
        more = view!("allcode", full = highlight(&full))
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
                "<span class=\"tok {}\">{}</span>",
                match c.name() {
                    "keyword" => "kw",
                    "type" => "ty",
                    "function" => "call",
                    "string" => "str",
                    "number" => "num",
                    "literal" => "self",
                    other => other,
                },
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
            "<p>One\ntwo.</p>\n<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n<div class=\"example\"><pre><code><span class=\"tok call\">f</span>(<span class=\"tok num\">1</span>)</code></pre></div>"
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
            blocks(&nested).contains("<h3 id=\"doc-errors\">Errors<a"),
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
        html.split("<code>")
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
        assert!(example(code).contains("<details class=\"allcode\">"));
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
            assert!(!html.contains("allcode"), "{html}");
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
