//! Doc tests (spec/lang/10-modules.md "Doc Tests", `crates/hd_tir/DESIGN.md`
//! §4.13.9): each fenced `hd` block in a documentation comment of a module
//! under the source root is a test of its own. Extraction reads only the
//! file's text: the `##` blocks (`lex.doc.*`), the declaration each
//! documents, and the fences. Each doc test becomes a synthetic program
//! whose lines map back to the `##` lines they came from
//! (`cli.test.doc.source`).

use hd_syntax::SyntaxKind;

/// One doc test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocTest {
    /// `doc <module>.<item>[i]`, or `doc <module>[i]` for module
    /// documentation (`cli.test.doc.name`).
    pub name: String,
    /// The program: the block's `use` lines, its top-level declarations
    /// and the contents of its top-level `tests:` blocks, then `it(NAME):`
    /// with the rest of the block as its trailing body
    /// (`module.test.doc.uses`, `module.test.doc.declarations`,
    /// `module.test.doc.tests-block`, `module.test.doc.body`).
    pub program: String,
    /// Byte range of the generated registration, excluding the original body.
    registration: std::ops::Range<usize>,
    /// The 1-based source line of each program line.
    pub lines: Vec<u32>,
    /// How many columns each program line's text sits right of where it
    /// sits in the block (`cli.test.doc.update-prefix`): [`BODY_INDENT`]
    /// in the test case's body, 0 or less for a line moved out of it.
    pub shifts: Vec<i32>,
    /// `CODE` of a `# error: CODE` line: a compile-fail doc test
    /// (`module.test.doc.compile-fail`).
    pub compile_fail: Option<String>,
    /// How many top-level statements the test case's body has.
    statements: usize,
}

/// One `##` block: its first line, indentation and text lines.
struct DocBlock {
    first: usize,
    last: usize,
    indent: usize,
    text: Vec<String>,
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The name a declaration line declares, if it is one: `fn`, `struct`,
/// `data`, `enum`, `trait` and `type` items, and in a body a field, a variant or a
/// method.
fn declared_name(line: &str, member: bool) -> Option<String> {
    let t = line.trim();
    let t = t.strip_prefix("pub ").unwrap_or(t);
    let ident = |s: &str| -> Option<String> {
        let name: String = s
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        (!name.is_empty()).then_some(name)
    };
    for kw in ["fn ", "struct ", "data ", "enum ", "trait ", "type "] {
        if let Some(rest) = t.strip_prefix(kw) {
            return ident(rest.trim_start());
        }
    }
    if member && !t.starts_with('#') && !t.starts_with('@') {
        // A field `name: T` or a variant `Name` or `Name(...)`.
        return ident(t);
    }
    None
}

/// Whether `line` is a module's lifecycle line
/// (`grammar.annot.module-line`).
fn lifecycle_line(line: &str) -> bool {
    ["@deprecated", "@experimental"].iter().any(|mark| {
        line.strip_prefix(mark)
            .is_some_and(|rest| !rest.starts_with(|c: char| c == '_' || c.is_alphanumeric()))
    })
}

/// The first line at or after `at` that is no attribute line: `@name`,
/// with its arguments, which may span lines (`@error(` ... `)`). A
/// parenthesis inside a string literal does not count.
/// Cost: one scan of the attribute lines a block's item has.
fn after_attributes(lines: &[&str], mut at: usize) -> usize {
    let mut depth = 0usize;
    while let Some(line) = lines.get(at) {
        if depth == 0 && !line.trim_start().starts_with('@') {
            return at;
        }
        let mut quoted = false;
        let mut escaped = false;
        for c in line.chars() {
            match c {
                _ if escaped => escaped = false,
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                '(' | '[' if !quoted => depth += 1,
                ')' | ']' if !quoted => depth = depth.saturating_sub(1),
                '#' if !quoted => break,
                _ => {}
            }
        }
        at += 1;
    }
    at
}

/// The type an `impl`, `struct`, `data`, `enum` or `trait` header line is about.
fn owner_name(line: &str) -> Option<String> {
    let t = line.trim();
    let t = t.strip_prefix("pub ").unwrap_or(t);
    let after = if let Some(rest) = t.strip_prefix("impl").filter(|r| r.starts_with([' ', '['])) {
        // A generic block, `impl[T < Ord] List[T]:`, names its owner after
        // its parameter list.
        let rest = skip_brackets(rest).trim_start();
        let rest = rest.split(':').next().unwrap_or(rest);
        rest.rsplit(" for ").next().unwrap_or(rest).trim()
    } else {
        ["struct ", "data ", "enum ", "trait "]
            .iter()
            .find_map(|kw| t.strip_prefix(kw))?
    };
    let name: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// `text` past a leading bracketed list, `[...]` with nested brackets;
/// `text` itself when it opens no list.
fn skip_brackets(text: &str) -> &str {
    if !text.starts_with('[') {
        return text;
    }
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return &text[i + 1..];
                }
            }
            _ => {}
        }
    }
    ""
}

/// The `##` blocks of a file, in order.
fn doc_blocks(lines: &[&str]) -> Vec<DocBlock> {
    let mut out: Vec<DocBlock> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("##") else {
            continue;
        };
        let text = rest.strip_prefix(' ').unwrap_or(rest).to_owned();
        let indent = indent_of(line);
        match out.last_mut() {
            Some(b) if b.last + 1 == i && b.indent == indent => {
                b.last = i;
                b.text.push(text);
            }
            _ => out.push(DocBlock {
                first: i,
                last: i,
                indent,
                text: vec![text],
            }),
        }
    }
    out
}

/// The doc tests of a package-relative file, named by its module path
/// below the package root (`pkg` for `src/lib.hd`). A file outside the
/// source root has none (`module.test.doc.block`).
#[must_use]
pub fn doc_tests(file: &str, text: &str) -> Vec<DocTest> {
    if !file.starts_with("src/") {
        return Vec::new();
    }
    let module = match crate::module_below(file).as_str() {
        "" => "pkg".to_owned(),
        m => m.to_owned(),
    };
    let lines: Vec<&str> = text.lines().collect();
    let blocks = doc_blocks(&lines);
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut out = Vec::new();
    for (bi, b) in blocks.iter().enumerate() {
        // `lex.doc.module.v2`: the first block, with no token before it but
        // the module's lifecycle line and a blank line after it, documents
        // the module.
        let before_blank = bi == 0
            && lines[..b.first].iter().enumerate().all(|(i, l)| {
                l.trim().is_empty()
                    || (l.trim_start().starts_with('#') && !l.trim_start().starts_with("##"))
                    || (i == 0 && lifecycle_line(l))
            });
        let after_blank = lines.get(b.last + 1).is_none_or(|l| l.trim().is_empty());
        let item = if bi == 0 && before_blank && after_blank && b.indent == 0 {
            None
        } else {
            // `lex.doc.attach`: the item's attributes are part of it, so
            // its name is on the first line after them.
            let Some(target) = lines.get(after_attributes(&lines, b.last + 1)) else {
                continue;
            };
            let member = b.indent > 0;
            let Some(name) = declared_name(target, member) else {
                continue;
            };
            if member {
                let owner = lines[..b.first]
                    .iter()
                    .rev()
                    .find(|l| !l.trim().is_empty() && indent_of(l) < b.indent)
                    .and_then(|l| owner_name(l));
                match owner {
                    Some(o) => Some(format!("{o}.{name}")),
                    None => continue,
                }
            } else {
                Some(name)
            }
        };
        let base = match &item {
            Some(i) => format!("doc {module}.{i}"),
            None => format!("doc {module}"),
        };
        // The fenced `hd` blocks of this comment (`module.test.doc.fence`).
        let mut fence: Option<(bool, Vec<(String, u32)>)> = None;
        for (k, t) in b.text.iter().enumerate() {
            let source_line = u32::try_from(b.first + k + 1).unwrap_or(u32::MAX);
            let trimmed = t.trim();
            if let Some(info) = trimmed.strip_prefix("```") {
                match fence.take() {
                    None => fence = Some((info.trim() == "hd", Vec::new())),
                    Some((true, body)) => {
                        let index =
                            if let Some((_, c)) = counts.iter_mut().find(|(n, _)| *n == base) {
                                *c += 1;
                                *c - 1
                            } else {
                                counts.push((base.clone(), 1));
                                0
                            };
                        out.push(program(&format!("{base}[{index}]"), &body));
                    }
                    Some((false, _)) => {}
                }
                continue;
            }
            if let Some((_, body)) = &mut fence {
                body.push((t.clone(), source_line));
            }
        }
    }
    out
}

/// How far a doc test's program indents each line of its `it` body: a
/// column there is this much past the column of the block's code
/// (`cli.test.doc.update-prefix`).
pub const BODY_INDENT: u32 = 4;

/// The code of a hidden line of a doc test (`module.test.doc.hidden`): a
/// line whose first character is `\`, without that marker and one space
/// after it. `\` is no hd token, so no hd line can start with it, and
/// `#` and `~` already mean something in hd. `None` for a shown line.
#[must_use]
pub fn hidden_line(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('\\')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// How many of `lines` are the doc test's `use` header: its leading `use`
/// lines and blank lines (`module.test.doc.uses`). A grouped `use` may span
/// lines: its lines stay with the header until its braces close. One pass;
/// a `#` comment's braces do not count.
fn header_len<'a>(lines: impl IntoIterator<Item = &'a str>) -> usize {
    let mut open = 0usize;
    let mut count = 0;
    for l in lines {
        let t = l.trim();
        let header = open > 0 || t.is_empty() || t.starts_with("use ") || t.starts_with("pub use ");
        if !header {
            break;
        }
        let code = t.split_once('#').map_or(t, |(c, _)| c);
        let opens = code.matches('{').count();
        open = (open + opens).saturating_sub(code.matches('}').count());
        count += 1;
    }
    count
}

/// An example's lines as `hd doc` shows them (`cli.doc.example.hidden`):
/// each line without its hidden-line marker, and whether it is hidden. The
/// `use` header is hidden with the marked lines. One pass over the lines.
#[must_use]
pub fn example_lines(code: &str) -> Vec<(bool, &str)> {
    let lines: Vec<(bool, &str)> = code
        .split('\n')
        .map(|l| hidden_line(l).map_or((false, l), |h| (true, h)))
        .collect();
    let header = header_len(lines.iter().map(|l| l.1));
    lines
        .into_iter()
        .enumerate()
        .map(|(i, (hidden, l))| (hidden || i < header, l))
        .collect()
}

/// Where a line of a doc test's block goes in its program.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The test case's body, indented by [`BODY_INDENT`].
    Body,
    /// The program's top level, with this many columns of indentation
    /// removed: a declaration, or a line inside a `tests:` block.
    Top(usize),
    /// A `tests:` block's own header line, which the program drops.
    Dropped,
}

/// A doc test's program as it is written: its text, and each line's source
/// line and shift.
#[derive(Default)]
struct Program {
    text: String,
    lines: Vec<u32>,
    shifts: Vec<i32>,
}

impl Program {
    fn push(&mut self, pad: u32, line: &str, at: u32, shift: i32) {
        if !line.trim().is_empty() {
            for _ in 0..pad {
                self.text.push(' ');
            }
        }
        self.text.push_str(line);
        self.text.push('\n');
        self.lines.push(at);
        self.shifts.push(shift);
    }
}

/// The role of each line of a doc test's block after its `use` lines
/// (`module.test.doc.declarations`, `module.test.doc.tests-block`), and
/// how many top-level statements stay in the body. The lines parse once
/// as a module, so a declaration is what the parser reads as one at top
/// level, decorated or not, whatever lines it spans.
fn roles(rest: &[(String, u32)]) -> (Vec<Role>, usize) {
    let blank = |l: &str| l.trim().is_empty();
    let base = rest
        .iter()
        .filter(|(l, _)| !blank(l))
        .map(|(l, _)| indent_of(l))
        .min()
        .unwrap_or(0);
    let mut source = String::new();
    for (l, _) in rest {
        source.push_str(l.get(base..).unwrap_or_default());
        source.push('\n');
    }
    let mut roles = vec![Role::Body; rest.len()];
    let parse = hd_syntax::parse(source.as_bytes());
    let toks = &parse.tokens;
    let line = |t: hd_base::TokenIdx| toks.line_of(toks.start[t.idx()]);
    let last = rest.len().saturating_sub(1);
    let mut statements = 0;
    for node in parse.tree.root().children() {
        let kind = node.kind();
        let decorated = toks.kind[node.first_token().idx()] == hd_syntax::TokenKind::At;
        let moved = decorated
            || matches!(
                kind,
                SyntaxKind::FnDecl
                    | SyntaxKind::StructDecl
                    | SyntaxKind::EnumDecl
                    | SyntaxKind::TraitDecl
                    | SyntaxKind::ImplDecl
                    | SyntaxKind::TypeDecl
                    | SyntaxKind::TestsBlock
            );
        if !moved {
            statements += 1;
            continue;
        }
        let (lo, hi) = (line(node.first_token()), line(node.last_token()).min(last));
        if kind == SyntaxKind::TestsBlock && lo < hi {
            // Its contents go to the top level, at the indentation of the
            // block's own top level.
            let inner = (lo + 1..=hi)
                .filter(|&i| !blank(&rest[i].0))
                .map(|i| indent_of(&rest[i].0))
                .min()
                .unwrap_or(base);
            roles[lo] = Role::Dropped;
            roles[lo + 1..=hi].fill(Role::Top(inner));
        } else if lo <= hi {
            roles[lo..=hi].fill(Role::Top(base));
        }
    }
    (roles, statements)
}

/// The synthetic program of one doc test: its leading `use` lines, its
/// top-level declarations and the contents of its top-level `tests:`
/// blocks, then the rest as the trailing body of `it(NAME)`, indented by
/// [`BODY_INDENT`]. Hidden lines are compiled without their marker
/// (`module.test.doc.hidden`), so a hidden declaration moves too.
fn program(name: &str, body: &[(String, u32)]) -> DocTest {
    // cost: one pass to drop the markers, one to find the `use` header.
    // A hidden line's text moves left by its marker's width.
    let mut marks = Vec::with_capacity(body.len());
    let body: Vec<(String, u32)> = body
        .iter()
        .map(|(l, at)| {
            let code = hidden_line(l).unwrap_or(l);
            marks.push(i32::try_from(l.len() - code.len()).unwrap_or(0));
            (code.to_owned(), *at)
        })
        .collect();
    let split = header_len(body.iter().map(|l| l.0.as_str()));
    let mut out = Program::default();
    for ((l, at), mark) in body[..split].iter().zip(&marks) {
        out.push(0, l, *at, -mark);
    }
    let rest = &body[split..];
    let marks = &marks[split..];
    let (roles, statements) = roles(rest);
    // cost: one parse of the block, then one pass per role.
    for (((l, at), role), mark) in rest.iter().zip(&roles).zip(marks) {
        if let Role::Top(by) = *role {
            let shift = i32::try_from(by).map_or(i32::MIN, |by| -by);
            out.push(0, l.get(by..).unwrap_or_default(), *at, shift - mark);
        }
    }
    let code = |(l, _): &&(String, u32)| {
        let t = l.trim();
        !t.is_empty() && !t.starts_with('#')
    };
    let case = rest
        .iter()
        .zip(&roles)
        .zip(marks)
        .filter(|((_, role), _)| **role == Role::Body)
        .map(|((line, _), mark)| (line, *mark));
    let it_line = case
        .clone()
        .map(|(line, _)| line)
        .find(|(l, _)| !l.trim().is_empty())
        .or_else(|| rest.first())
        .map_or_else(|| body.last().map_or(1, |b| b.1), |b| b.1);
    let start = out.text.len();
    out.push(0, &format!("it(\"{name}\"):"), it_line, 0);
    if !case.clone().any(|(line, _)| code(&line)) {
        out.push(BODY_INDENT, "pass", it_line, 0);
    }
    let registration = start..out.text.len();
    let shift = i32::try_from(BODY_INDENT).unwrap_or(i32::MAX);
    for ((l, at), mark) in case {
        out.push(BODY_INDENT, l, *at, shift - mark);
    }
    let compile_fail = body.iter().find_map(|(l, _)| {
        l.split_once("# error:").map(|(_, code)| {
            code.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        })
    });
    DocTest {
        name: name.to_owned(),
        program: out.text,
        registration,
        lines: out.lines,
        shifts: out.shifts,
        compile_fail,
        statements,
    }
}

impl DocTest {
    /// The program as one REPL input, in the compiler's declaration order:
    /// the `use` lines and top-level declarations, then the test case's
    /// body. A REPL input checks each top-level statement as its own body
    /// (`cli.repl.input-types`), so a body of several statements becomes
    /// one suspending function, called once, to keep its own inference
    /// (`types.literal.local.class.open`). One statement stays at the top
    /// level, which keeps an expression's shown value (`cli.repl.value`).
    /// The session keeps the uses, the declarations and that function;
    /// the body's bindings are its locals and end with the call.
    /// cost: one pass over the body, and one lex of the head to name the
    /// function when the body is wrapped.
    #[must_use]
    pub fn repl_input(&self) -> String {
        use std::fmt::Write as _;
        let head = &self.program[..self.registration.start];
        let body = &self.program[self.registration.end..];
        let mut input = String::with_capacity(self.program.len() + 32);
        input.push_str(head);
        if self.statements > 1 {
            let lexed = hd_syntax::lex(head.as_bytes());
            let taken = hd_syntax::top_level_names_from_tokens(head, &lexed.tokens);
            // One of the first `taken.len() + 1` names is free.
            let name = (0..=taken.len())
                .map(|n| match n {
                    0 => "example".to_owned(),
                    n => format!("example_{n}"),
                })
                .find(|name| !taken.contains(name))
                .unwrap_or_default();
            // Without the blank lines around it, as the function's suite.
            let first = body
                .find(|c: char| !c.is_whitespace())
                .map_or(0, |i| body[..i].rfind('\n').map_or(0, |n| n + 1));
            let _ = writeln!(
                input,
                "fn {name}!():\n{}\n{name}!()",
                body[first..].trim_end()
            );
        } else {
            let pad = BODY_INDENT as usize;
            for line in body.lines() {
                let _ = writeln!(
                    input,
                    "{}",
                    line.get(pad..)
                        .filter(|_| !line.trim().is_empty())
                        .unwrap_or(line)
                );
            }
        }
        let prefix = testing_import(&input);
        input.insert_str(0, prefix);
        input
    }
}

/// The REPL lacks the doc-test assertion prelude. Look only at bare
/// calls and respect explicit imports, including grouped imports.
/// cost: one lex and two linear scans, independent of the number of calls.
fn testing_import(text: &str) -> &'static str {
    use hd_syntax::TokenKind::{ColonColon, Dot, Ident, KwFn, LParen};
    if !text.contains("assert") {
        return "";
    }
    let lexed = hd_syntax::lex(text.as_bytes());
    let tokens = &lexed.tokens;
    let mut needed = [false; 2];
    for (i, pair) in tokens.kind.windows(2).enumerate() {
        if pair != [Ident, LParen]
            || (i > 0 && matches!(tokens.kind[i - 1], Dot | ColonColon | KwFn))
        {
            continue;
        }
        match &text[tokens.start[i] as usize..tokens.end[i] as usize] {
            "assert" => needed[0] = true,
            "assert_equal" => needed[1] = true,
            _ => {}
        }
    }
    if !needed.contains(&true) {
        return "";
    }
    for name in hd_syntax::top_level_names_from_tokens(text, tokens) {
        match name.as_str() {
            "assert" => needed[0] = false,
            "assert_equal" => needed[1] = false,
            _ => {}
        }
    }
    match (needed[0], needed[1]) {
        (true, true) => "use std.testing.{assert, assert_equal}\n",
        (true, false) => "use std.testing.assert\n",
        (false, true) => "use std.testing.assert_equal\n",
        (false, false) => "",
    }
}

#[cfg(test)]
mod tests {
    use super::doc_tests;

    #[test]
    fn a_generic_impl_blocks_methods_are_doc_tests() {
        let text = include_str!("doctest_generic_impl.hd");
        let names: Vec<String> = doc_tests("src/pair.hd", text)
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, ["doc pair.Pair.swap[0]", "doc pair.Pair.show[0]"]);
    }

    #[test]
    fn names_programs_and_lines() {
        let text = "## Text helpers.\n##\n## ```hd\n## use pkg.text.{slugify}\n##\n## slugify(\"a\")\n## ```\n\n## Turns a title into a slug.\n##\n## ```hd\n## use pkg.text.{slugify}\n## use std.testing.assert_equal\n##\n## assert_equal(slugify(\"A B\"), \"A-B\", reason=\"r\")\n## ```\n##\n## ```text\n## not a test\n## ```\n## ```hd\n## use pkg.text.{slugify}\n##\n## x := slugify(1)  # error: type-mismatch\n## ```\npub fn slugify(title: string) -> string:\n    title\n\npub struct Slug:\n    ## The text.\n    ##\n    ## ```hd\n    ## use pkg.text.{Slug}\n    ## ```\n    text: string\n";
        let tests = doc_tests("src/text.hd", text);
        let names: Vec<&str> = tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "doc text[0]",
                "doc text.slugify[0]",
                "doc text.slugify[1]",
                "doc text.Slug.text[0]"
            ]
        );
        assert_eq!(
            tests[1].program,
            "use pkg.text.{slugify}\nuse std.testing.assert_equal\n\nit(\"doc text.slugify[0]\"):\n    assert_equal(slugify(\"A B\"), \"A-B\", reason=\"r\")\n"
        );
        assert_eq!(tests[1].lines, [12, 13, 14, 15, 15]);
        assert_eq!(tests[1].shifts, [0, 0, 0, 0, 4]);
        assert_eq!(tests[2].compile_fail.as_deref(), Some("type-mismatch"));
        assert!(
            tests[3]
                .program
                .ends_with("it(\"doc text.Slug.text[0]\"):\n    pass\n")
        );
        assert_eq!(
            doc_tests(
                "src/lib.hd",
                "## M.\n\n## ```hd\n## x := 1\n## ```\npub fn f() -> i32: 1\n"
            )[0]
            .name,
            "doc pkg.f[0]"
        );
        assert!(doc_tests("tests/a.hd", text).is_empty());
    }

    #[test]
    fn declarations_and_tests_blocks_go_to_the_top_level() {
        let tests = doc_tests("src/lib.hd", include_str!("doctest_declarations.hd"));
        assert_eq!(
            tests.iter().map(|t| t.program.as_str()).collect::<String>(),
            include_str!("doctest_declarations.programs.hd")
        );
        let input = tests[0].repl_input();
        assert!(input.find("fn twice").unwrap() < input.find("# a statement").unwrap());
        assert!(!tests[2].repl_input().contains("pass"));
        // Each program line keeps its source line; the `tests:` header goes.
        assert_eq!(
            tests[0].lines,
            [
                4, 5, 6, 7, 8, 10, 11, 12, 15, 16, 17, 19, 20, 21, 13, 9, 13, 14, 22
            ]
        );
        assert_eq!(
            tests[0].shifts,
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -4, -4, -4, 0, 4, 4, 4, 4]
        );
    }

    /// `lex.doc.module.v2`: the module's lifecycle line may precede its
    /// documentation, whose blocks stay the module's.
    #[test]
    fn a_module_mark_keeps_the_module_doc() {
        let names: Vec<String> = doc_tests("src/text.hd", include_str!("doctest_module_mark.hd"))
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, ["doc text[0]", "doc text.slugify[0]"]);
    }

    /// `module.test.doc.block`, `lex.doc.attach`: an item's attributes,
    /// one line or several, are part of it, so a block above them is a
    /// doc test of the item, a member's too.
    #[test]
    fn a_block_above_attributes_documents_the_item_below_them() {
        let text = include_str!("doctest_attributed_items.hd");
        let names: Vec<String> = doc_tests("src/store.hd", text)
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(
            names,
            [
                "doc store.Point[0]",
                "doc store.SaveError[0]",
                "doc store.SaveError.Full[0]"
            ]
        );
    }

    /// The local form: an example's statements stay one body in its REPL
    /// input, so a literal's class stays open across them
    /// (`types.literal.local.class.open`), and its declarations stay at
    /// the top.
    #[test]
    fn a_repl_input_checks_the_example_body_as_one_function() {
        let text = "## ```hd\n## fn read(n: *mut i32) -> i32: *n\n## n := box(0)\n## read(n)\n## ```\npub fn f(): pass\n";
        let tests = doc_tests("src/lib.hd", text);
        assert_eq!(
            tests[0].repl_input(),
            "fn read(n: *mut i32) -> i32: *n\nfn example!():\n    n := box(0)\n    read(n)\nexample!()\n"
        );
    }

    /// The top-level form: declarations stay declarations, one statement
    /// stays at the top level so an expression shows its value, and a
    /// wrapper never takes a name the example declares.
    #[test]
    fn a_repl_input_keeps_top_level_declarations_and_one_statement() {
        let repl = |text: &str| doc_tests("src/lib.hd", text)[0].repl_input();
        assert_eq!(
            repl("## ```hd\n## fn twice(x: i32) -> i32: x * 2\n## ```\npub fn f(): pass\n"),
            "fn twice(x: i32) -> i32: x * 2\n"
        );
        assert_eq!(
            repl("## ```hd\n## fn one() -> i32: 1\n## one()\n## ```\npub fn f(): pass\n"),
            "fn one() -> i32: 1\none()\n"
        );
        assert_eq!(
            repl(
                "## ```hd\n## fn example() -> i32: 1\n## x := example()\n## x + 1\n## ```\npub fn f(): pass\n"
            ),
            "fn example() -> i32: 1\nfn example_1!():\n    x := example()\n    x + 1\nexample_1!()\n"
        );
    }

    #[test]
    fn hidden_lines_compile_without_their_marker() {
        let tests = doc_tests("src/lib.hd", include_str!("doctest_hidden.hd"));
        // The empty marked line ends the program with a blank line.
        assert_eq!(
            tests[0].program,
            format!("{}\n", include_str!("doctest_hidden_program.hd"))
        );
        assert_eq!(
            tests[0].repl_input(),
            include_str!("doctest_hidden_repl.hd")
        );
        // A hidden declaration goes to the top level like a shown one.
        let tests = doc_tests("src/lib.hd", include_str!("doctest_hidden_declaration.hd"));
        assert_eq!(
            tests[0].program,
            include_str!("doctest_hidden_declaration_program.hd")
        );
        assert_eq!(
            tests[0].repl_input(),
            include_str!("doctest_hidden_declaration_repl.hd")
        );
        assert_eq!(tests[0].lines, [2, 3, 4, 5, 6, 6]);
        // The marked lines sit left of their block text by the marker, two columns.
        assert_eq!(tests[0].shifts, [0, 0, -2, -2, 0, 4]);
        let source = include_str!("doctest_example_lines.hd");
        let shown = super::example_lines(source.strip_suffix('\n').unwrap_or(source));
        assert_eq!(
            shown,
            [
                (true, "use a.b"),
                (true, ""),
                (true, "x := 1"),
                (true, "if x > 0:"),
                (false, "    go(x)"),
                (false, "end()")
            ]
        );
    }
}
