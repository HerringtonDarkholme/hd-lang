//! The formatter (`selfhost/src/fmt`), an hd program that this `hd` runs:
//! for `hd fmt` and for the language server.

use hd_diag::Diagnostic;

use crate::selfhost::{Instance, start_formatter};

/// The formatter, whose instance formats every text it is given.
pub(crate) struct Formatter(Instance);

impl Default for Formatter {
    fn default() -> Self {
        Formatter(Instance {
            name: "the formatter",
            start: start_formatter,
            running: None,
        })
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
    /// cost: the parse and the layout, O(the text), and one copy of the
    /// text in and out; the first call loads the program's image.
    pub(crate) fn format(&mut self, text: &str) -> Result<String, Refused> {
        // An empty job ends the instance, and an empty file is formatted.
        if text.is_empty() {
            return Ok(String::new());
        }
        let columns = self
            .0
            .run(text.as_bytes().to_vec(), &mut |_| Vec::new())
            .map_err(Refused::Stage)?;
        let wrong = |why: String| Refused::Stage(format!("the formatter failed: {why}"));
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
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hd_driver::selfhost::{Front, Given};

    use super::{Formatter, Refused};
    use crate::selfhost::Instance;

    static STARTS: AtomicUsize = AtomicUsize::new(0);

    /// Gives each text back; the text `trap` ends it, as a trap does.
    struct Echo {
        ended: bool,
    }

    impl Front for Echo {
        fn run(
            &mut self,
            job: Vec<u8>,
            mut given: Given,
            _: &mut dyn FnMut(&str) -> Vec<u8>,
        ) -> Result<Given, String> {
            self.ended |= job == b"trap";
            if self.ended {
                return Err("it ended".to_owned());
            }
            if let Given::Unit(columns) = &mut given {
                columns[0] = Some(job);
            }
            Ok(given)
        }
    }

    #[test]
    fn a_text_after_one_that_ends_the_formatter_starts_another() {
        let mut formatter = Formatter(Instance {
            name: "the formatter",
            start: || {
                STARTS.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(Echo { ended: false }))
            },
            running: None,
        });
        let mut formats = |text| match formatter.format(text) {
            Ok(text) => text,
            Err(Refused::Stage(why)) => why,
            Err(Refused::Syntax(_)) => "syntax".to_owned(),
        };
        assert_eq!(formats("trap"), "the formatter failed: it ended");
        assert_eq!(formats("a"), "a");
        assert_eq!(formats("b"), "b");
        assert_eq!(STARTS.load(Ordering::Relaxed), 2);
    }
}
