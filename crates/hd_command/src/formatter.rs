//! The formatter (`selfhost/src/fmt`), an hd program that this `hd` runs:
//! for `hd fmt` and for the language server.

use hd_diag::Diagnostic;
use hd_driver::selfhost::{Front, Given};

use crate::selfhost::start_formatter;

/// One instance of the formatter, started by the first text that needs it
/// and kept for the texts after it.
#[derive(Default)]
pub(crate) struct Formatter {
    running: Option<Box<dyn Front>>,
}

/// Why a text has no formatted one.
pub(crate) enum Refused {
    /// It does not parse (`cli.fmt.syntax-error`).
    Syntax(Vec<Diagnostic>),
    /// The formatter is not there, or it failed.
    Stage(String),
}

impl Formatter {
    /// What `hd fmt` writes for `text`.
    ///
    /// cost: the parse and the layout, O(the text), and one copy of the
    /// text in and out; the first call loads the program's image.
    pub(crate) fn format(&mut self, text: &str) -> Result<String, Refused> {
        // An empty job ends the instance, and an empty file is formatted.
        if text.is_empty() {
            return Ok(String::new());
        }
        let given = self.run(text).map_err(Refused::Stage)?;
        let wrong = |why: String| Refused::Stage(format!("the formatter failed: {why}"));
        let columns = match given {
            Given::Unit(columns) => *columns,
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => return Err(wrong("it gave a file's columns".to_owned())),
        };
        let [formatted, diagnostics, ..] = columns;
        if let Some(formatted) = formatted {
            return String::from_utf8(formatted).map_err(|e| wrong(e.to_string()));
        }
        let Some(list) = diagnostics else {
            return Err(wrong("it gave no column".to_owned()));
        };
        let len = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let diagnostics =
            hd_syntax::columns::decode_diagnostics(&list, len).map_err(|e| wrong(e.0))?;
        Err(Refused::Syntax(diagnostics))
    }

    fn run(&mut self, text: &str) -> Result<Given, String> {
        let running = match &mut self.running {
            Some(running) => running,
            none => none.insert(start_formatter()?),
        };
        let given = Given::Unit(Box::default());
        running
            .run(text.as_bytes().to_vec(), given, &mut |_| Vec::new())
            .map_err(|why| format!("the formatter failed: {why}"))
    }
}
