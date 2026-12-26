//! The documentation of source files as the `lex` stage reads it
//! (`selfhost/src/doc/examples.hd`): what each file includes
//! (`cli.doc.include`), and its doc tests (spec/lang/10-modules.md
//! "Doc Tests").

use std::sync::Arc;

use hd_base::HashMap;

use crate::Texts;
use crate::fields::{Answer, Job};

/// A source file.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    /// What the lines of its doc tests name.
    pub file: &'a str,
    /// Its module below the package root, empty for the root's.
    pub module: &'a str,
    pub text: &'a str,
}

/// What is read of a file's documentation. Each holds the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wants {
    Includes,
    DocTests,
    /// Also each doc test's REPL input.
    Inputs,
}

/// What a file's documentation holds.
#[derive(Clone, Debug, Default)]
pub struct Documentation {
    /// The path of each include line below its root, in order.
    pub includes: Vec<String>,
    pub tests: Vec<DocTest>,
}

/// One doc test.
#[derive(Clone, Debug)]
pub struct DocTest {
    /// `doc <module>.<item>[i]`, or `doc <module>[i]` for module
    /// documentation (`cli.test.doc.name`).
    pub name: String,
    /// The block as its documentation writes it.
    pub code: String,
    /// The program: its `use` lines and declarations, then `it(NAME):` with
    /// the rest of the block as its trailing body
    /// (`module.test.doc.body`).
    pub program: String,
    /// Where each line of the program comes from.
    pub lines: Vec<Line>,
    /// `CODE` of a `# error: CODE` line: a compile-fail doc test
    /// (`module.test.doc.compile-fail`).
    pub compile_fail: Option<String>,
    /// The program as one REPL input, when it is wanted.
    pub repl_input: Option<String>,
}

/// Where a line of a doc test's program comes from (`cli.test.doc.source`).
#[derive(Clone, Debug)]
pub struct Line {
    /// The source, or the included file as its reader names it.
    pub file: Arc<str>,
    /// The 1-based line in `file`.
    pub line: u32,
    /// Whether the line is the source's own, not an included file's.
    pub comment: bool,
    /// The 0-based line of [`DocTest::code`].
    pub at: usize,
    /// How many columns the line's text sits right of where it sits in the
    /// block (`cli.test.doc.update-prefix`).
    pub shift: i32,
}

/// An include line whose file cannot be read (`cli.doc.include.span`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncludeError {
    /// The path as written.
    pub path: String,
    pub message: String,
    /// The 1-based line, and the columns of its comment's start and end.
    pub line: usize,
    pub column: usize,
    pub end_column: usize,
}

/// Reads an included file by its path below the root: the name that lines
/// give it, and its text.
pub type Read<'a> = &'a mut dyn FnMut(&str) -> Result<(Arc<str>, Arc<str>), String>;

impl Texts {
    /// The documentation of each of `files`, whose includes are below
    /// `root`, "package" or "std". An include line that cannot be read ends
    /// its file.
    ///
    /// cost: one job for all files, and one request per include line.
    ///
    /// # Errors
    /// The stage failed, or gave something else.
    pub fn documentation(
        &self,
        root: &str,
        wants: Wants,
        files: &[Source<'_>],
        read: Read<'_>,
    ) -> Result<Vec<Result<Documentation, IncludeError>>, String> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut job = Job::new(root);
        job.number(wants as usize);
        job.list(files, |job, source| {
            job.text(source.module);
            job.text(source.text);
        });
        let mut names = HashMap::<String, Arc<str>>::default();
        let answered = self.answer(&job.finish(), &mut |request| {
            let request = String::from_utf8_lossy(request);
            let path = request.strip_prefix("include ").unwrap_or_default();
            let (sign, text) = match read(path) {
                Ok((name, text)) => {
                    names.insert(path.to_owned(), name);
                    (b'+', text)
                }
                Err(why) => (b'-', why.into()),
            };
            [&[sign], text.as_bytes()].concat()
        })?;
        let mut answer = Answer::new(&answered);
        (files.iter())
            .map(|source| one(&mut answer, &Arc::from(source.file), &names))
            .collect()
    }
}

fn number<T: std::str::FromStr>(answer: &mut Answer<'_>) -> Result<T, String> {
    let text = answer.text()?;
    text.parse()
        .map_err(|_| format!("the `lex` stage gave `{text}` for a number"))
}

fn one(
    answer: &mut Answer<'_>,
    source: &Arc<str>,
    names: &HashMap<String, Arc<str>>,
) -> Result<Result<Documentation, IncludeError>, String> {
    if answer.flag()? {
        let texts: [String; 2] = (answer.texts()?.try_into())
            .map_err(|_| "the `lex` stage gave no include error".to_owned())?;
        let [path, message] = texts;
        return Ok(Err(IncludeError {
            path,
            message,
            line: number(answer)?,
            column: number(answer)?,
            end_column: number(answer)?,
        }));
    }
    let includes = answer.texts()?;
    let mut files = vec![Arc::clone(source)];
    for path in &includes {
        let name = names.get(path).ok_or("the `lex` stage read no such file")?;
        files.push(Arc::clone(name));
    }
    let tests = answer.list(|a| {
        Ok(DocTest {
            name: a.text()?.to_owned(),
            code: a.text()?.to_owned(),
            program: a.text()?.to_owned(),
            lines: a.list(|a| {
                let file: usize = number(a)?;
                Ok(Line {
                    file: Arc::clone(files.get(file).ok_or("a line of no file")?),
                    line: number(a)?,
                    comment: file == 0,
                    at: number(a)?,
                    shift: number(a)?,
                })
            })?,
            compile_fail: a.texts()?.pop(),
            repl_input: a.texts()?.pop(),
        })
    })?;
    Ok(Ok(Documentation { includes, tests }))
}
