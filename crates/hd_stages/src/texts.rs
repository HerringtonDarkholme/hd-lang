//! The lexer of texts outside a file's parse, on the `lex` stage
//! (`selfhost/src/bin/lex_stage.hd`): what `hd_syntax::lex` and
//! `hd_syntax::highlight` call, what finds a build's modules, and what reads
//! documentation ([`crate::examples`]).

use std::sync::{Mutex, PoisonError};

use hd_syntax::Lexed;
use hd_syntax::columns::Columns;
use hd_syntax::highlight::{Class, Spans};

use crate::{Front, Given, UnitColumns};

/// One instance of the stage, started by the first text and kept for the
/// texts after it. One that fails is dropped, and the next text starts
/// another.
///
/// cost: per text, one job: its bytes in, its columns out. Threads take
/// turns.
pub struct Texts {
    start: fn() -> Result<Box<dyn Front>, String>,
    running: Mutex<Option<Box<dyn Front>>>,
}

impl Texts {
    /// Runs the instance that `start` gives.
    #[must_use]
    pub const fn new(start: fn() -> Result<Box<dyn Front>, String>) -> Texts {
        Texts {
            start,
            running: Mutex::new(None),
        }
    }

    /// The tokens of `text`.
    ///
    /// # Errors
    /// The stage failed, or its columns make no tokens.
    pub fn lex(&self, text: &str) -> Result<Lexed, String> {
        let given = Given::Syntax(Box::new(Columns::new(text.as_bytes())));
        let Given::Syntax(columns) = self.job(text.as_bytes(), b't', given, &mut |_| Vec::new())?
        else {
            return Err("the `lex` stage gave no tokens".to_owned());
        };
        columns.finish_tokens().map_err(|e| e.0)
    }

    /// The highlighting of `line`.
    ///
    /// # Errors
    /// The stage failed, or gave something else.
    pub fn highlight(&self, line: &str) -> Result<Spans, String> {
        let columns = self.columns(line.as_bytes(), b'h', &mut |_| Vec::new())?;
        let [Some(colored), Some(operators), ..] = columns else {
            return Err("the `lex` stage gave no highlighting".to_owned());
        };
        spans(&colored, &operators, line)
            .ok_or_else(|| "the `lex` stage gave a span outside its line".to_owned())
    }

    /// The answer to `job`, one of documentation, whose requests `ask`
    /// answers.
    pub(crate) fn answer(
        &self,
        job: &[u8],
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let [Some(answer), ..] = self.columns(job, b'd', ask)? else {
            return Err("the `lex` stage gave no answer".to_owned());
        };
        Ok(answer)
    }

    /// The answer to `job`, about a build's modules
    /// (`selfhost/src/modules/job.hd`), whose requests `ask` answers.
    ///
    /// # Errors
    /// The stage failed.
    pub fn modules(&self, job: &[u8], ask: hd_syntax::Ask<'_>) -> Result<Vec<u8>, String> {
        let [Some(answer), ..] = self.columns(job, b'm', ask)? else {
            return Err("the `lex` stage gave no modules".to_owned());
        };
        Ok(answer)
    }

    fn columns(
        &self,
        text: &[u8],
        what: u8,
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        match self.job(text, what, Given::Unit(Box::default()), ask)? {
            Given::Unit(columns) => Ok(*columns),
            Given::Syntax(_) => Err("the `lex` stage gave tokens it was not asked for".to_owned()),
        }
    }

    fn job(
        &self,
        text: &[u8],
        what: u8,
        given: Given,
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        let mut job = Vec::with_capacity(text.len() + 1);
        job.extend_from_slice(text);
        job.push(what);
        let mut slot = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let mut running = match slot.take() {
            Some(running) => running,
            None => (self.start)()?,
        };
        let given = running.run(job, given, ask)?;
        *slot = Some(running);
        Ok(given)
    }
}

/// The spans of `line`, or `None` when one is no text of it.
fn spans(colored: &[u8], operators: &[u8], line: &str) -> Option<Spans> {
    let range = |bytes: &[u8]| {
        let (words, _) = bytes.as_chunks::<4>();
        let [lo, hi] = [0, 1].map(|k| u32::from_le_bytes(words[k]) as usize);
        line.get(lo..hi).map(|_| (lo, hi))
    };
    let (colored, rest) = colored.as_chunks::<9>();
    let (operators, more) = operators.as_chunks::<8>();
    if !rest.is_empty() || !more.is_empty() {
        return None;
    }
    let colored = colored.iter().map(|record| {
        let (lo, hi) = range(record)?;
        Some((lo, hi, Class::of(record[8])?))
    });
    Some(Spans {
        colored: colored.collect::<Option<_>>()?,
        operators: operators.iter().map(|o| range(o)).collect::<Option<_>>()?,
    })
}

#[cfg(test)]
mod tests {
    use hd_syntax::highlight::Class;

    use crate::testing::{install_parser, lex};
    use crate::{Front, Given};

    use super::{Texts, spans};

    /// A text's tokens, an empty one's and one with an error included, and
    /// a line's colors and operators, from one instance.
    #[test]
    fn a_text_is_lexed_and_a_line_highlighted() {
        let words = |text: &str| -> Vec<String> {
            let tokens = lex(text.as_bytes()).tokens;
            (0..tokens.len())
                .map(|k| text[tokens.start[k] as usize..tokens.end[k] as usize].to_owned())
                .collect()
        };
        assert_eq!(
            words("fn f(x: i32) # é"),
            ["fn", "f", "(", "x", ":", "i32", ")"]
        );
        assert!(words("").is_empty());
        assert_eq!(lex(b"\"open").diagnostics.len(), 1);
        install_parser();
        let line = "x := f(\"é $x\") -> Item # c";
        let found = hd_syntax::highlight::spans(line);
        let shown: Vec<_> = (found.colored.iter())
            .map(|&(lo, hi, class)| (&line[lo..hi], class))
            .collect();
        assert_eq!(
            shown,
            [
                ("f", Class::Function),
                ("\"é ", Class::Str),
                ("$x", Class::Interpolation),
                ("\"", Class::Str),
                ("Item", Class::Type),
                ("# c", Class::Comment),
            ]
        );
        let operators: Vec<_> = (found.operators.iter())
            .map(|&(lo, hi)| &line[lo..hi])
            .collect();
        assert_eq!(operators, [":=", "->"]);
    }

    #[test]
    fn a_span_that_is_no_text_of_the_line_is_refused() {
        let span = |lo: u32, hi: u32, class: u8| {
            let mut record = [lo.to_le_bytes(), hi.to_le_bytes()].concat();
            record.push(class);
            spans(&record, &[], "é")
        };
        assert!(span(0, 2, 7).is_some());
        assert!(span(0, 1, 7).is_none(), "inside a character");
        assert!(span(0, 3, 7).is_none(), "past the end");
        assert!(span(0, 2, 8).is_none(), "no class");
        assert!(spans(&[0; 8], &[], "é").is_none(), "a part of a record");
    }

    /// Ends at its first job, as a stage that traps does.
    struct Ends;

    impl Front for Ends {
        fn run(
            &mut self,
            _: Vec<u8>,
            _: Given,
            _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<Given, String> {
            Err("it ended".to_owned())
        }
    }

    #[test]
    fn a_stage_that_fails_is_dropped() {
        let texts = Texts::new(|| Ok(Box::new(Ends)));
        for _ in 0..2 {
            assert_eq!(texts.lex("a").unwrap_err(), "it ended");
            assert!(texts.running.lock().unwrap().is_none());
        }
    }
}
