//! Merge AST list boundaries with resolved type spans. A single code element
//! retains the original text for copy, filtering and the page facts.
use super::{
    Cx, Site,
    items::Signature,
    markup::{escape, highlight},
};
use std::fmt::Write as _;

pub(super) fn width(s: &str) -> String {
    format!("w{}", (s.chars().count().div_ceil(5) * 5).clamp(30, 160))
}
pub(super) fn href(cx: &Cx<'_, '_>, module: &str, path: &str) -> Option<String> {
    let at = |ext| Site {
        module,
        ..cx.site(ext)
    };
    cx.links?
        .signature(path, &at("md"), &at("html"))
        .map(|(_, h)| h)
}

pub(super) type Generics<'a> = hd_base::HashSet<&'a str>;

/// Index a head once for all its members.
pub(super) fn generics(sig: &Signature) -> Generics<'_> {
    sig.generic_names.iter().map(String::as_str).collect()
}

pub(super) fn render(sig: &Signature, module: &str, cx: &Cx<'_, '_>, end: usize) -> String {
    render_in(sig, module, cx, end, &Generics::default())
}

/// cost: merge three ordered streams (tokens, links and list separators).
/// No reflow pass clones the signature for a particular viewport.
pub(super) fn render_in(
    sig: &Signature,
    module: &str,
    cx: &Cx<'_, '_>,
    end: usize,
    outer: &Generics<'_>,
) -> String {
    let text = &sig.text[..end];
    if cx.item.is_some()
        && let Some(f) = cx.facts
    {
        f.borrow_mut().block(text, module, &sig.generic_names);
    }
    let tokens = hd_syntax::lex(text.as_bytes()).tokens;
    let mut extra = Vec::new();
    let mut defaults = Vec::new();
    let own = generics(sig);
    let generic = |word: &str| own.contains(word) || outer.contains(word);
    for (i, kind) in tokens.kind.iter().enumerate() {
        let start = tokens.start[i] as usize;
        let end = tokens.end[i] as usize;
        let word = &text[start..end];
        if *kind == hd_syntax::TokenKind::Eq {
            defaults.push(start);
        }
        let class = match kind {
            hd_syntax::TokenKind::Lifetime => "life",
            hd_syntax::TokenKind::Ident if generic(word) => "generic",
            _ if word == "fn" && text[end..].starts_with('!') => "async",
            _ if i > 0
                && (tokens.kind[i - 1] == hd_syntax::TokenKind::KwFn
                    || (i > 1
                        && tokens.kind[i - 2] == hd_syntax::TokenKind::KwFn
                        && text[tokens.start[i - 1] as usize..start].trim() == "!"))
                && *kind == hd_syntax::TokenKind::Ident =>
            {
                "call"
            }
            _ => continue,
        };
        extra.push((start..end, class));
    }
    let mut defaults = defaults.into_iter().peekable();
    let mut extra = extra.into_iter().peekable();
    let mut plain = |out: &mut String, mut from: usize, to: usize| {
        while let Some((range, class)) = extra.next_if(|(r, _)| r.start < to) {
            if range.start < from {
                continue;
            }
            out.push_str(&highlight(&text[from..range.start]));
            let _ = write!(
                out,
                "<span class=\"tok {class}\">{}</span>",
                escape(&text[range.clone()])
            );
            from = range.end;
        }
        out.push_str(&highlight(&text[from..to]));
    };
    let mut types = sig.types.iter().take_while(|r| r.end <= end).peekable();
    let mut at = 0;
    let mut out = String::new();
    let mut emit = |out: &mut String, to: usize| {
        while let Some(range) = types.next_if(|r| r.start < to) {
            let path = &text[range.clone()];
            if !generic(path)
                && let Some(url) = href(cx, module, path)
            {
                plain(out, at, range.start);
                let _ = write!(
                    out,
                    "<a class=\"tok ty symbol-link\" href=\"{}\">{}</a>",
                    escape(&url),
                    escape(path)
                );
                at = range.end;
            }
        }
        plain(out, at, to);
        at = to;
    };
    for (generic, points) in &sig.lists {
        let close = points[points.len() - 1];
        if close >= end {
            break;
        }
        emit(&mut out, points[0] + 1);
        if *generic {
            let _ = write!(out, "<span class=\"generics {}\">", width(&text[..=close]));
        } else {
            out.push_str("<span class=\"params\">");
        }
        for pair in points.windows(2) {
            let lo = pair[0] + 1;
            let hi = pair[1] + usize::from(pair[1] != close);
            let start = hi - text[lo..hi].trim_start().len();
            if start > lo {
                out.push_str("<span class=\"sp\">");
                emit(&mut out, start);
                out.push_str("</span>");
            }
            if hi > start {
                out.push_str("<span class=\"param\">");
                while defaults.next_if(|&at| at < start).is_some() {}
                if let Some(eq) = defaults.next_if(|&at| at < hi) {
                    emit(&mut out, eq);
                    out.push_str("<span class=\"defaultArg\">");
                    emit(&mut out, hi);
                    out.push_str("</span>");
                } else {
                    emit(&mut out, hi);
                }
                out.push_str("</span>");
            }
        }
        out.push_str("</span>");
    }
    if let Some((_, page)) = &cx.item
        && let Some((_, owner)) = page.rsplit_once('.')
    {
        for (range, name) in &sig.inline {
            if range.end > end {
                break;
            }
            emit(&mut out, range.start);
            let _ = write!(out, "<span id=\"{}.{}\">", escape(owner), escape(name));
            emit(&mut out, range.end);
            out.push_str("</span>");
        }
    }
    emit(&mut out, end);
    out
}
