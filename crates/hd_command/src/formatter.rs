//! The formatter (`selfhost/src/fmt`), an hd program that this `hd` runs:
//! for `hd fmt` and for the language server.

use hd_diag::Diagnostic;

use crate::selfhost::start_formatter;
use crate::stage_jobs::Jobs;

/// One formatter for the texts of a command or a server.
pub(crate) struct Formatter(Jobs);

impl Default for Formatter {
    fn default() -> Self {
        Formatter(Jobs::new("formatter", start_formatter))
    }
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
    /// cost: the parse and the layout, O(the text), and [`Jobs::run`]'s.
    pub(crate) fn format(&mut self, text: &str) -> Result<String, Refused> {
        // An empty job ends the instance, and an empty file is formatted.
        if text.is_empty() {
            return Ok(String::new());
        }
        let columns = self.0.run(text.as_bytes().to_vec());
        let [formatted, diagnostics, ..] = columns.map_err(Refused::Stage)?;
        let wrong = |why: &str| Refused::Stage(self.0.failed(why));
        if let Some(formatted) = formatted {
            return String::from_utf8(formatted).map_err(|e| wrong(&e.to_string()));
        }
        let Some(list) = diagnostics else {
            return Err(wrong("it gave no column"));
        };
        let len = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let diagnostics =
            hd_syntax::columns::decode_diagnostics(&list, len).map_err(|e| wrong(&e.0))?;
        Err(Refused::Syntax(diagnostics))
    }
}
