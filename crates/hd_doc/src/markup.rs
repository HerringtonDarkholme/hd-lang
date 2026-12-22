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
                let _ = write!(out, "<code>{}</code>", highlight(code));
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
    // Inline code is highlighted like a block (owner, 2026-12-21); its text,
    // and so its facts key, is unchanged.
    let events = events.into_iter().map(|event| match event {
        Event::Code(text) => {
            Event::InlineHtml(CowStr::from(format!("<code>{}</code>", highlight(&text))))
        }
        event => event,
    });
    pulldown_cmark::html::push_html(&mut out, events);
    out
}

/// Mark omitted lines and indentation in one highlighted block. Both
/// views have the same full text and therefore the same compiler offsets.
/// cost: a fixed number of line passes, one highlight per source line.
pub(crate) fn example(code: &str) -> String {
    let lines = hd_project::example_lines(code);
    let visible = |(hidden, line): &(bool, &str)| !hidden && !line.trim().is_empty();
    let first = lines.iter().position(visible);
    let last = lines.iter().rposition(visible);
    let indent = lines
        .iter()
        .filter(|l| visible(l))
        .map(|(_, line)| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let toggle = first.is_some() && lines.iter().any(|l| l.0);
    let mut body = String::new();
    for (i, (hidden, line)) in lines.into_iter().enumerate() {
        let newline = if i == 0 { "" } else { "\n" };
        let omitted = toggle && (hidden || Some(i) < first || Some(i) > last);
        let first_shown = toggle && Some(i) == first;
        let width = line.len() - line.trim_start().len();
        let pad = if toggle && !omitted && line.is_char_boundary(indent) {
            indent.min(width)
        } else {
            0
        };
        if omitted {
            body.push_str("<span class=\"omitted\">");
        }
        if first_shown && i > 0 {
            body.push_str("<span class=\"omitted\">\n</span>");
        } else {
            body.push_str(newline);
        }
        let _ = write!(
            body,
            "<span class=\"line\" style=\"--i:{width}ch;--short:{}ch\">",
            width - pad
        );
        if pad > 0 {
            let _ = write!(
                body,
                "<span class=\"omitted\">{}</span>",
                escape(&line[..pad])
            );
        }
        body.push_str(&highlight(&line[pad..]));
        body.push_str("</span>");
        if omitted {
            body.push_str("</span>");
        }
    }
    let more = if toggle {
        view!("allcode")
    } else {
        String::new()
    };
    view!("example", code = body, more = more)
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
        let mut operators = Vec::new();
        let spans =
            hd_syntax::highlight::spans_with_operators(line, |lo, hi| operators.push((lo, hi)));
        let mut operators = operators.into_iter().peekable();
        // Both streams are ordered and disjoint. Emit the operators in
        // each uncolored gap, including the tail, in one forward pass.
        let mut plain = |out: &mut String, mut from: usize, to: usize| {
            while let Some((lo, hi)) = operators.next_if(|&(lo, _)| lo < to) {
                out.push_str(&escape(&line[from..lo]));
                let _ = write!(
                    out,
                    "<span class=\"tok op\">{}</span>",
                    escape(&line[lo..hi])
                );
                from = hi;
            }
            out.push_str(&escape(&line[from..to]));
        };
        for (lo, hi, c) in spans {
            if lo < at || hi <= lo {
                continue;
            }
            plain(&mut out, at, lo);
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
        plain(&mut out, at, line.len());
    }
    out
}

/// A code block; an `hd` block's tokens carry the website's `tok`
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

/// Keep the author's Markdown, dropping destinations and replacing doc
/// shortcuts with CLI names. Parser offsets leave example source untouched.
/// cost: one `CommonMark` pass and one copy of each retained text range.
pub(super) fn plain(text: &str, resolve: impl Fn(&str) -> Option<String>) -> String {
    use pulldown_cmark::{Event, Parser, Tag};
    if !text.contains('[') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (event, range) in Parser::new(text).into_offset_iter() {
        if range.start < at {
            continue;
        }
        match event {
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                let raw = &text[range.clone()];
                let Some(label) = raw.strip_prefix('!').unwrap_or(raw).strip_prefix('[') else {
                    continue;
                };
                let Some(end) = label.find("](") else {
                    continue;
                };
                out.push_str(&text[at..range.start]);
                out.push_str(&label[..end]);
                at = range.end;
            }
            Event::Code(name)
                if range.start > at
                    && text[..range.start].ends_with('[')
                    && text[range.end..].starts_with(']')
                    && !name.contains([' ', '[', ']', '`']) =>
            {
                out.push_str(&text[at..range.start - 1]);
                let _ = write!(out, "`{}`", resolve(&name).as_deref().unwrap_or(&name));
                at = range.end + 1;
            }
            _ => {}
        }
    }
    out.push_str(&text[at..]);
    out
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
        // Inline code is highlighted like a block, so a type name is a type.
        assert_eq!(
            inline("`Pixels` and `fn px(count: i32)`"),
            "<code><span class=\"tok ty\">Pixels</span></code> and <code><span class=\"tok kw\">fn</span> <span class=\"tok call\">px</span>(count: <span class=\"tok ty\">i32</span>)</code>"
        );
        assert_eq!(
            blocks("One\ntwo.\n\n- a\n- b\n\n```hd\nf(1)\n```"),
            "<p>One\ntwo.</p>\n<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n<div class=\"example\"><pre><code><span class=\"line\" style=\"--i:0ch;--short:0ch\"><span class=\"tok call\">f</span>(<span class=\"tok num\">1</span>)</span></code></pre></div>"
        );
    }

    #[test]
    fn compound_operators_stay_whole_in_uncolored_gaps() {
        let html = super::highlight("x:=a..=b -> T::Item == y # ->");
        let operators: Vec<_> = html
            .split("<span class=\"tok op\">")
            .skip(1)
            .map(|part| part.split_once("</span>").unwrap().0)
            .collect();
        assert_eq!(operators, [":=", "..=", "-&gt;", "::", "=="]);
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

    /// Read both views of the same code element, skipping nested markup.
    fn parts(code: &str) -> [String; 2] {
        let html = example(code);
        assert_eq!(html.matches("<pre>").count(), 1);
        assert_eq!(html.matches("<code>").count(), 1);
        let code = html
            .split_once("<code>")
            .unwrap()
            .1
            .split_once("</code>")
            .unwrap()
            .0;
        let mut hidden = 0;
        let mut shown = String::new();
        let mut full = String::new();
        for part in code.split('<') {
            let (tag, text) = part.split_once('>').unwrap_or(("", part));
            if tag == "span class=\"omitted\"" || (hidden > 0 && tag.starts_with("span ")) {
                hidden += 1;
            } else if hidden > 0 && tag == "/span" {
                hidden -= 1;
            }
            full.push_str(text);
            if hidden == 0 {
                shown.push_str(text);
            }
        }
        [shown, full].map(|s| {
            s.replace("&gt;", ">")
                .replace("&lt;", "<")
                .replace("&quot;", "\"")
        })
    }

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
        assert!(example(code).contains("<label class=\"allcode\">"));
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
