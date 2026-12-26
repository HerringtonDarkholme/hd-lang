//! Source-only file facts and their existing cache wire form. Shared by
//! native std manifest generation and the driver's module graph/cache.
use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_syntax::{HeaderKind, HeaderSkeleton, Lexed, TokenBuf, TokenKind};
use std::sync::OnceLock;

/// A byte range of a text: start and end.
type Range = (u32, u32);

/// The spans an entry module's capability rows are reported at
/// (`Run::entry_capabilities`), from a full parse: a function of the text
/// and the module path, kept with the skim so a warm run does not parse
/// the entry module again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryFacts {
    /// The top-level `main`'s header and its requirement row, if written.
    pub main: Option<(Range, Option<Range>)>,
    /// The first top-level statement, a task's init.
    pub init: Option<(u32, u32)>,
}

/// A library `use` line past its path: whether it is `pub`, whether it is
/// grouped, and each grouped name with the local name it binds
/// (`use M.{a, b as c}` gives `(a, a)` and `(b, c)`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UseShape {
    pub public: bool,
    pub grouped: bool,
    pub names: Vec<(String, String)>,
}

/// The tokens of `toks` that start in the bytes `lo..hi`.
fn tokens_in(toks: &TokenBuf, (lo, hi): (usize, usize)) -> std::ops::Range<usize> {
    let before = |at: usize| toks.start.partition_point(|&start| (start as usize) < at);
    before(lo)..before(hi)
}

impl UseShape {
    /// The shape of the `use` line at `lo..hi` of `text`, whose tokens are
    /// `toks` (its range starts at `use`, after any `pub`). Cost: a binary
    /// search, and the line's tokens.
    fn of(text: &str, toks: &TokenBuf, (lo, hi): Range) -> UseShape {
        let (lo, hi) = (lo as usize, (hi as usize).min(text.len()));
        let line_start = text[..lo].rfind('\n').map_or(0, |i| i + 1);
        let public = text[line_start..lo].trim() == "pub";
        let line = &text[lo..hi];
        let Some(open) = line.find('{') else {
            return UseShape {
                public,
                ..UseShape::default()
            };
        };
        let mut names = Vec::new();
        // Each item is `name` or `name as local`, items split by commas.
        let mut item: Vec<&str> = Vec::new();
        // Whether the item holds a token no well-formed item has.
        let mut malformed = false;
        let mut flush = |item: &mut Vec<&str>, malformed: &mut bool| {
            if !*malformed && let Some(&name) = item.first() {
                let local = if item.len() >= 3 && item[1] == "as" {
                    item[2]
                } else {
                    name
                };
                names.push((name.to_owned(), local.to_owned()));
            }
            item.clear();
            *malformed = false;
        };
        for i in tokens_in(toks, (lo + open + 1, hi)) {
            let t = &text[toks.start[i] as usize..toks.end[i] as usize];
            match toks.kind[i] {
                hd_syntax::TokenKind::Ident => item.push(t),
                hd_syntax::TokenKind::RawIdent => item.push(t.trim_matches('`')),
                hd_syntax::TokenKind::Comma => flush(&mut item, &mut malformed),
                hd_syntax::TokenKind::RBrace => break,
                // Any other token makes the item malformed, which the
                // parser reports; it names nothing the module graph may
                // follow. The lexer keeps comments and line breaks apart,
                // so they are no tokens here.
                _ => malformed = true,
            }
        }
        flush(&mut item, &mut malformed);
        UseShape {
            public,
            grouped: true,
            names,
        }
    }

    fn write(&self, w: &mut Writer) {
        w.u8(u8::from(self.public) | (u8::from(self.grouped) << 1));
        w.len_of(&self.names);
        for (name, local) in &self.names {
            w.str(name);
            w.str(local);
        }
    }

    fn read(r: &mut Reader<'_>) -> UseShape {
        let flags = r.u8();
        UseShape {
            public: flags & 1 != 0,
            grouped: flags & 2 != 0,
            names: (0..r.count())
                .map(|_| (r.str().to_owned(), r.str().to_owned()))
                .collect(),
        }
    }
}

/// What a file's skeleton and tokens say of it, before its module's uses
/// are resolved against the module table: a function of the text alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSkim {
    pub source_hash: Hash128,
    pub api_text_hash: Hash128,
    /// What checking one of the file's templates reads of it
    /// (`HeaderSkeleton::template_text_hash`).
    pub template_text_hash: Hash128,
    pub token_hash: Hash128,
    /// The hash of the attached documentation, the only comments that
    /// affect generated metadata; plain comments keep cache reuse.
    pub doc_hash: Hash128,
    /// The text's length in bytes, which ends its last code line.
    pub len: u32,
    /// The start of each code line (`HeaderSkeleton::code_lines`).
    pub code_lines: Vec<u32>,
    /// The LF line, from 0, each code line starts: what a frame's line in
    /// a `check` entry is relative to, so positions read no text.
    pub code_line_numbers: Vec<u32>,
    /// The byte range of each `use` line outside a `tests:` block
    /// (`HeaderSkeleton::uses`): the uses that make unit edges.
    pub use_lines: Vec<(u32, u32)>,
    /// The module path each of `use_lines` names as written, its root not
    /// yet resolved. Kept so a module's uses resolve without its text.
    pub use_paths: Vec<String>,
    /// What each of `use_lines` names past its path ([`UseShape`]): the
    /// module graph follows `pub use` chains through it without the text.
    pub use_shapes: Vec<UseShape>,
    /// The path of each `use` line of a `tests:` block, as written. Test
    /// code makes no unit edge (`module.cycle.test-code`); these widen
    /// only the test role's closure.
    pub test_uses: Vec<String>,
    pub has_tests_block: bool,
    /// Whether a decorator of the text is named `host`, so it may declare a
    /// host trait, which `check_host_declarations` then parses it for.
    pub host_marker: bool,
    /// Whether the text names `derive` or `Structure`, so it may opt in to
    /// a derivation template (`Run::template_sources`).
    pub derives: bool,
    /// Whether the text holds a fence (`` ``` ``), so it may hold a doc
    /// test.
    pub fences: bool,
    /// A documentation include may hold tests even without a source fence.
    pub doc_includes: bool,
    /// Whether every line holding a token is part of a `use` line, so the
    /// file declares nothing ([`only_uses`]).
    pub only_uses: bool,
    /// The header span of a top-level `pub fn main` or `main!`, which
    /// `cli.exe.unselected-main.lint` is about.
    pub public_main: Option<(u32, u32)>,
    /// The header span of a top-level `main` or `main!` that is not
    /// `pub` (`module.entry.private-main.lint`).
    pub private_main: Option<(u32, u32)>,
    /// The offset of each newline, in a text that may register a test case
    /// (it holds `it(` or `it_`): what places a case on its line without
    /// the text (test planning). `None` in any other text.
    pub newlines: Option<Vec<u32>>,
    /// An entry module's [`EntryFacts`], set once a run parses it.
    pub entry: OnceLock<EntryFacts>,
}

/// Whether a decorator is named `host`. Cost: one look at each token.
fn names_host(text: &str, tokens: &TokenBuf) -> bool {
    tokens.kind.windows(2).enumerate().any(|(k, pair)| {
        let named = tokens.start[k + 1] as usize..tokens.end[k + 1] as usize;
        *pair == [TokenKind::At, TokenKind::Ident] && text.get(named) == Some("host")
    })
}

/// Whether every line of `lines`, the starts of the lines on which a token
/// starts, is part of one of `use_lines`, so the file declares nothing:
/// the line holding each use's start through its end, a group continued
/// on later lines included. A documentation comment declares nothing
/// either: a module's documentation (`lex.doc.module.v2`) is for tools,
/// and any other attaches to a declaration on a later line, which counts.
/// So a facade's documentation never gives it items the module graph's
/// parent edges read (#3368). Cost: two binary searches per `use` line.
fn only_uses(lines: &[u32], use_lines: &[(u32, u32)]) -> bool {
    let covered: usize = use_lines
        .iter()
        .map(|&(lo, hi)| {
            let first = lines.partition_point(|&c| c <= lo).saturating_sub(1);
            lines.partition_point(|&c| c < hi).saturating_sub(first)
        })
        .sum();
    covered >= lines.len()
}

impl FileSkim {
    /// The skim of a text that nothing reads, for a module whose own is not
    /// known: an empty file's, lexed by nothing.
    #[must_use]
    pub fn empty() -> FileSkim {
        Self::of_syntax("", &Lexed::default(), HeaderSkeleton::empty())
    }

    /// The skim of `text` from its tokens and its skeleton: those the syntax
    /// stage gave, whose tokens the parse takes next (#2625), or for std
    /// those its build read (`hd_syntax::columns::read_files`).
    #[must_use]
    pub fn of_syntax(text: &str, lexed: &Lexed, sk: HeaderSkeleton) -> FileSkim {
        let path_of = |&(lo, hi): &(u32, u32)| {
            written_path(text.get(lo as usize..hi as usize).unwrap_or("")).to_owned()
        };
        let test_uses = sk.test_uses.iter().map(path_of).collect();
        let main_header = |public: bool| {
            sk.bodies
                .iter()
                .filter(|b| b.kind == HeaderKind::Function && b.header_indent == 0)
                .find(|b| {
                    let header = (b.header_start as usize, b.body_start as usize);
                    main_visibility(text, &lexed.tokens, header) == Some(public)
                })
                .map(|b| (b.header_start, b.body_start))
        };
        let use_paths = sk.uses.iter().map(path_of).collect();
        let use_shapes = (sk.uses.iter())
            .map(|&r| UseShape::of(text, &lexed.tokens, r))
            .collect();
        let docs = doc_key(text, lexed);
        let tokens = &lexed.tokens;
        let token_lines: Vec<u32> = (tokens.line_start.iter().zip(&tokens.line_tok))
            .filter(|(_, first)| first.get().is_some())
            .map(|(&start, _)| start)
            .collect();
        FileSkim {
            source_hash: sk.source_hash,
            api_text_hash: sk.api_text_hash,
            template_text_hash: sk.template_text_hash,
            token_hash: sk.token_hash,
            doc_hash: docs.0,
            len: u32::try_from(text.len()).unwrap_or(u32::MAX),
            has_tests_block: sk.bodies.iter().any(|b| b.kind == HeaderKind::Tests),
            host_marker: names_host(text, tokens),
            derives: text.contains("derive") || text.contains("Structure"),
            fences: text.contains("```"),
            doc_includes: docs.2,
            only_uses: only_uses(&token_lines, &sk.uses),
            public_main: main_header(true),
            private_main: main_header(false),
            newlines: (text.contains("it(") || text.contains("it_")).then(|| {
                text.bytes()
                    .enumerate()
                    .filter(|&(_, b)| b == b'\n')
                    .map(|(i, _)| u32::try_from(i).unwrap_or(u32::MAX))
                    .collect()
            }),
            entry: OnceLock::new(),
            code_line_numbers: lf_lines_of(text, &sk.code_lines),
            code_lines: sk.code_lines,
            use_lines: sk.uses,
            use_paths,
            use_shapes,
            test_uses,
        }
    }

    pub fn write(&self, w: &mut Writer) {
        w.hash(self.source_hash);
        w.hash(self.api_text_hash);
        w.hash(self.template_text_hash);
        w.hash(self.token_hash);
        w.hash(self.doc_hash);
        w.u32(self.len);
        w.len_of(&self.code_lines);
        for (&l, &n) in self.code_lines.iter().zip(&self.code_line_numbers) {
            w.u32(l);
            w.u32(n);
        }
        w.len_of(&self.use_lines);
        for &(lo, hi) in &self.use_lines {
            w.u32(lo);
            w.u32(hi);
        }
        for p in &self.use_paths {
            w.str(p);
        }
        for shape in &self.use_shapes {
            shape.write(w);
        }
        w.len_of(&self.test_uses);
        for u in &self.test_uses {
            w.str(u);
        }
        w.u8(u8::from(self.has_tests_block));
        w.u8(u8::from(self.host_marker));
        w.u8(u8::from(self.derives));
        w.u8(u8::from(self.fences)
            | (u8::from(self.doc_includes) << 1)
            | (u8::from(self.only_uses) << 2));
        let span = |w: &mut Writer, span: Option<(u32, u32)>| match span {
            Some((lo, hi)) => {
                w.u8(1);
                w.u32(lo);
                w.u32(hi);
            }
            None => w.u8(0),
        };
        span(w, self.public_main);
        span(w, self.private_main);
        match &self.newlines {
            Some(lines) => {
                w.u8(1);
                w.len_of(lines);
                for &l in lines {
                    w.u32(l);
                }
            }
            None => w.u8(0),
        }
        match self.entry.get() {
            Some(facts) => {
                w.u8(1);
                span(w, facts.main.map(|(head, _)| head));
                span(w, facts.main.and_then(|(_, row)| row));
                span(w, facts.init);
            }
            None => w.u8(0),
        }
    }

    pub fn read(r: &mut Reader<'_>) -> FileSkim {
        let source_hash = r.hash();
        let api_text_hash = r.hash();
        let template_text_hash = r.hash();
        let token_hash = r.hash();
        let doc_hash = r.hash();
        let len = r.u32();
        let (code_lines, code_line_numbers) = (0..r.count()).map(|_| (r.u32(), r.u32())).unzip();
        let use_lines: Vec<(u32, u32)> = (0..r.count()).map(|_| (r.u32(), r.u32())).collect();
        let use_paths = use_lines.iter().map(|_| r.str().to_owned()).collect();
        let use_shapes = use_lines.iter().map(|_| UseShape::read(r)).collect();
        let test_uses = (0..r.count()).map(|_| r.str().to_owned()).collect();
        let has_tests_block = r.u8() != 0;
        let host_marker = r.u8() != 0;
        let derives = r.u8() != 0;
        let docs = r.u8();
        let fences = docs & 1 != 0;
        let doc_includes = docs & 2 != 0;
        let only_uses = docs & 4 != 0;
        let span = |r: &mut Reader<'_>| (r.u8() != 0).then(|| (r.u32(), r.u32()));
        let public_main = span(r);
        let private_main = span(r);
        let newlines = (r.u8() != 0).then(|| (0..r.count()).map(|_| r.u32()).collect());
        let entry = OnceLock::new();
        if r.u8() != 0 {
            let head = span(r);
            let row = span(r);
            let init = span(r);
            let _ = entry.set(EntryFacts {
                main: head.map(|h| (h, row)),
                init,
            });
        }
        FileSkim {
            source_hash,
            api_text_hash,
            template_text_hash,
            token_hash,
            doc_hash,
            len,
            code_lines,
            code_line_numbers,
            use_lines,
            use_paths,
            use_shapes,
            test_uses,
            has_tests_block,
            host_marker,
            derives,
            fences,
            doc_includes,
            only_uses,
            public_main,
            private_main,
            newlines,
            entry,
        }
    }
}

/// The LF line, from 0, of each of `starts` (sorted offsets) in `text`:
/// one pass over the text up to the last.
fn lf_lines_of(text: &str, starts: &[u32]) -> Vec<u32> {
    let (mut at, mut line) = (0usize, 0u32);
    starts
        .iter()
        .map(|&s| {
            let s = (s as usize).min(text.len()).max(at);
            let newlines = text.get(at..s).unwrap_or_default().matches('\n').count();
            line = line.saturating_add(u32::try_from(newlines).unwrap_or(u32::MAX));
            at = s;
            line
        })
        .collect()
}

/// The module path a `use` line (`HeaderSkeleton::uses`, from its `use`)
/// names as written: `use a.b.{c}` and `use a.b as c` name `a.b`.
fn written_path(line: &str) -> &str {
    let rest = line.strip_prefix("use").unwrap_or(line);
    let path = rest.split(".{").next().unwrap_or(rest);
    path.split(" as ").next().unwrap_or(path).trim()
}

/// The hash of `text`'s attached documentation, each documented token
/// and its documentation's text, over its tokens `lexed`; with the bytes
/// of documentation it hashed. Doc comments come in source order, so the
/// lines above one token are a run: its documentation is read and hashed
/// once, at the run's first line, not once per line (#2510). Cost: a
/// binary search per doc comment, and the text of each documented
/// token's block once. The same census records whole include directives.
fn doc_key(text: &str, lexed: &Lexed) -> (Hash128, usize, bool) {
    let mut bytes = 0;
    let mut includes = false;
    let mut key = hd_base::StableHasher::new("own-docs-v2");
    if text.contains("##") {
        let toks = &lexed.tokens;
        let mut last = None;
        for (i, kind) in toks.com_kind.iter().enumerate() {
            includes = includes || super::doc_include_at(text, lexed, i).is_some();
            if *kind != hd_syntax::CommentKind::Doc {
                continue;
            }
            let token = toks.start.partition_point(|start| *start < toks.com_end[i]);
            let token = u32::try_from(token).expect("token index");
            if last.replace(token) == Some(token) {
                continue;
            }
            let doc = hd_syntax::doc_text(text, toks, hd_base::TokenIdx::from_raw(token));
            if !doc.is_empty() {
                key.u32(token);
                key.str(&doc);
                bytes += doc.len();
            }
        }
    }
    (key.finish(), bytes, includes)
}

/// Whether the top-level function header at the bytes `header` of `text`,
/// whose tokens are `t`, declares `main` or `main!`, and if so whether it
/// is `pub`. The header is read as tokens, so spacing and comments between
/// `pub`, `fn` and the name do not matter.
fn main_visibility(text: &str, t: &TokenBuf, header: (usize, usize)) -> Option<bool> {
    let range = tokens_in(t, header);
    let first = range.start;
    let kinds = &t.kind[range];
    let public = kinds.first() == Some(&hd_syntax::TokenKind::KwPub);
    let at = usize::from(public);
    let named_main = kinds.get(at) == Some(&hd_syntax::TokenKind::KwFn)
        && kinds.get(at + 1) == Some(&hd_syntax::TokenKind::Ident)
        && text.get(t.start[first + at + 1] as usize..t.end[first + at + 1] as usize)
            == Some("main");
    let after = at + 2 + usize::from(kinds.get(at + 2) == Some(&hd_syntax::TokenKind::Bang));
    (named_main
        && matches!(
            kinds.get(after),
            Some(hd_syntax::TokenKind::LParen | hd_syntax::TokenKind::LBracket)
        ))
    .then_some(public)
}

#[cfg(test)]
mod tests {
    use super::{FileSkim, UseShape};

    fn skim(text: &str) -> FileSkim {
        let syntax = hd_stages::testing::syntax(text);
        FileSkim::of_syntax(text, &syntax.lexed, syntax.skeleton)
    }

    #[test]
    fn include_discovery_uses_doc_comments_and_survives_the_skim_wire() {
        let source = include_str!("file_skim_doc_include.hd");
        let found = skim(source);
        assert!(found.doc_includes);
        assert!(!found.fences);
        let mut w = hd_base::wire::Writer::default();
        found.write(&mut w);
        let mut r = hd_base::wire::Reader::new(&w.bytes);
        let restored = FileSkim::read(&mut r);
        assert!(r.ok() && r.at_end());
        assert!(restored.doc_includes);
        assert!(!restored.fences);
        assert!(!skim(include_str!("file_skim_doc_include_string.hd")).doc_includes);
    }

    /// Each attached documentation block is hashed once: the bytes hashed
    /// grow with the block, not with its square (#2510). The inputs are
    /// the issue's: `n` lines of `## x` above one function.
    #[test]
    fn documentation_is_hashed_once_per_block() {
        let hashed = |n: usize| {
            let text = "## x\n".repeat(n) + include_str!("file_skim_documented.hd");
            super::doc_key(&text, &crate::lex(text.as_bytes())).1
        };
        let (small, large) = (hashed(100), hashed(1_000));
        // `x` joined by newlines: 2n - 1 bytes.
        assert_eq!((small, large), (199, 1_999));
    }

    /// A file declares nothing when every line holding a token is a `use`
    /// line: a module's documentation, a plain comment and a multi-line
    /// group keep that, and the skim's wire keeps the answer. A
    /// documented declaration ends it (#3368).
    #[test]
    fn documentation_declares_nothing() {
        let only_uses = |text: &str| {
            let found = skim(text);
            let mut w = hd_base::wire::Writer::default();
            found.write(&mut w);
            let mut r = hd_base::wire::Reader::new(&w.bytes);
            let restored = FileSkim::read(&mut r);
            assert!(r.ok() && r.at_end());
            assert_eq!(restored.only_uses, found.only_uses, "{text}");
            found.only_uses
        };
        assert!(only_uses(include_str!("file_skim_facade.hd")));
        assert!(only_uses(include_str!("file_skim_documented_facade.hd")));
        assert!(!only_uses(include_str!("file_skim_facade_with_item.hd")));
    }

    /// Only a decorator marks a host trait, so a file that writes `host` and
    /// `@` elsewhere is not parsed for one.
    #[test]
    fn a_decorator_named_host_marks_a_file() {
        assert!(skim(include_str!("file_skim_host_trait.hd")).host_marker);
        assert!(!skim(include_str!("file_skim_host_elsewhere.hd")).host_marker);
    }

    #[test]
    fn the_empty_skim_is_an_empty_files() {
        assert_eq!(FileSkim::empty(), skim(""));
    }

    fn names(line: &str) -> Vec<(String, String)> {
        let at = u32::try_from(line.find("use").expect("a use line")).expect("short");
        let end = u32::try_from(line.len()).expect("short");
        UseShape::of(line, &crate::lex(line.as_bytes()).tokens, (at, end)).names
    }

    /// A grouped use's names with the local names they bind; an item
    /// holding a token no well-formed item has names nothing.
    #[test]
    fn grouped_names_and_malformed_items() {
        let pair = |n: &str, l: &str| (n.to_owned(), l.to_owned());
        assert_eq!(
            names("use pkg.shop.{a, b as c, `d`,}"),
            [pair("a", "a"), pair("b", "c"), pair("d", "d")]
        );
        assert_eq!(
            names("use pkg.shop.{a, b.c, d}"),
            [pair("a", "a"), pair("d", "d")]
        );
        assert_eq!(
            names("use pkg.shop.{a, b"),
            [pair("a", "a"), pair("b", "b")]
        );
    }
}
