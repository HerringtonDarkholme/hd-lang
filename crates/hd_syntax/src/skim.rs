//! What a file's text says before its uses are resolved, and the form in which
//! the driver's record and std's manifest keep it. The syntax stage computes
//! it (`selfhost/src/syntax/file_skim.hd`) and gives it in that form.

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};

/// A library `use` line past its path: whether it is `pub`, whether it is
/// grouped, and each grouped name with the local name it binds
/// (`use M.{a, b as c}` gives `(a, a)` and `(b, c)`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UseShape {
    pub public: bool,
    pub grouped: bool,
    pub names: Vec<(String, String)>,
}

impl UseShape {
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

/// What a file's tokens say of it, before its module's uses
/// are resolved against the module table: a function of the text alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSkim {
    pub source_hash: Hash128,
    pub api_text_hash: Hash128,
    /// The hash of what checking one of the file's templates reads of it;
    /// the source's hash in a file without one.
    pub template_text_hash: Hash128,
    /// The hash of the code lines' contents: the source without plain
    /// comments, blank lines and trailing whitespace, so a comment edit keeps
    /// it.
    pub token_hash: Hash128,
    /// The hash of the attached documentation, the only comments that
    /// affect generated metadata; plain comments keep cache reuse.
    pub doc_hash: Hash128,
    /// The text's length in bytes, which ends its last code line.
    pub len: u32,
    /// The start of each code line: a line on which a token or a documentation
    /// comment starts.
    pub code_lines: Vec<u32>,
    /// The LF line, from 0, each code line starts: what a frame's line in
    /// a `check` entry is relative to, so positions read no text.
    pub code_line_numbers: Vec<u32>,
    /// The byte range of each `use` line outside a `tests:` block: the uses
    /// that make unit edges.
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
    /// What each of `test_uses` names past its path.
    pub test_shapes: Vec<UseShape>,
    pub has_tests_block: bool,
    /// Whether the text holds both `@` and `host`, so it may declare a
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
    /// file declares nothing: its documentation is for tools, and any other
    /// is attached to a declaration, which counts (#3368).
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
    /// What stands for each word that the file may call a method by
    /// (`words` in `selfhost/src/syntax/skim.hd`), in order.
    pub words: Vec<u32>,
}

impl FileSkim {
    /// The skim of a module that this run reads nothing of: it declares
    /// nothing and uses nothing.
    #[must_use]
    pub fn empty() -> FileSkim {
        FileSkim {
            only_uses: true,
            ..FileSkim::default()
        }
    }

    /// The skim a stage gives as one column, of a source of `len` bytes, or
    /// `None` for bytes it never makes. cost: O(bytes), one copy of each list.
    pub(crate) fn of_column(bytes: &[u8], len: u32) -> Option<FileSkim> {
        let mut r = Reader::new(bytes);
        let skim = FileSkim::read(&mut r);
        let inside = skim.len == len
            && skim.code_lines.iter().all(|at| *at <= len)
            && skim.use_lines.iter().all(|(lo, hi)| lo <= hi && *hi <= len);
        (r.ok() && r.at_end() && inside).then_some(skim)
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
        for shape in &self.test_shapes {
            shape.write(w);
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
        w.len_of(&self.words);
        for &word in &self.words {
            w.u32(word);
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
        let test_uses: Vec<String> = (0..r.count()).map(|_| r.str().to_owned()).collect();
        let test_shapes = test_uses.iter().map(|_| UseShape::read(r)).collect();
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
        let words = (0..r.count()).map(|_| r.u32()).collect();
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
            test_shapes,
            has_tests_block,
            host_marker,
            derives,
            fences,
            doc_includes,
            only_uses,
            public_main,
            private_main,
            newlines,
            words,
        }
    }
}
