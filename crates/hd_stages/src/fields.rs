//! The form of the documentation stages' jobs and of their answers
//! (`selfhost/src/doc/fields.hd`): a list of fields. A field is its length
//! in decimal, a newline and its bytes; a list is its length as a field,
//! then its elements.

/// Writes a job.
#[derive(Default)]
pub struct Job(Vec<u8>);

impl Job {
    /// A job of the kind `kind`, its first field.
    #[must_use]
    pub fn new(kind: &str) -> Job {
        let mut job = Job::default();
        job.text(kind);
        job
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend(bytes.len().to_string().bytes());
        self.0.push(b'\n');
        self.0.extend(bytes);
    }

    pub fn text(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    pub fn number(&mut self, n: usize) {
        self.text(&n.to_string());
    }

    pub fn flag(&mut self, on: bool) {
        self.number(usize::from(on));
    }

    /// The elements of `list`, each as `one` writes it.
    pub fn list<T>(
        &mut self,
        list: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>,
        mut one: impl FnMut(&mut Job, T),
    ) {
        let list = list.into_iter();
        self.number(list.len());
        for each in list {
            one(self, each);
        }
    }

    /// A value that may be missing: a list of none or one.
    pub fn maybe(&mut self, text: Option<&str>) {
        self.list(text, Job::text);
    }

    pub fn pairs(&mut self, pairs: &[(String, String)]) {
        self.list(pairs, |job, (a, b)| {
            job.text(a);
            job.text(b);
        });
    }

    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// Reads an answer.
pub struct Answer<'a>(&'a [u8]);

impl<'a> Answer<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Answer<'a> {
        Answer(bytes)
    }

    /// # Errors
    /// The answer has no such field.
    pub fn bytes(&mut self) -> Result<&'a [u8], String> {
        let wrong = || "the stage's answer is cut short".to_owned();
        let end = self.0.iter().position(|b| *b == b'\n').ok_or_else(wrong)?;
        let len: usize = std::str::from_utf8(&self.0[..end])
            .ok()
            .and_then(|n| n.parse().ok())
            .ok_or_else(wrong)?;
        let (field, rest) = self.0[end + 1..].split_at_checked(len).ok_or_else(wrong)?;
        self.0 = rest;
        Ok(field)
    }

    /// # Errors
    /// The answer has no such field.
    pub fn text(&mut self) -> Result<&'a str, String> {
        std::str::from_utf8(self.bytes()?)
            .map_err(|e| format!("the stage's answer is not UTF-8: {e}"))
    }

    /// # Errors
    /// The answer has no such field.
    pub fn number<T: std::str::FromStr<Err: std::fmt::Display>>(&mut self) -> Result<T, String> {
        self.text()?
            .parse()
            .map_err(|e| format!("the stage's answer has no number: {e}"))
    }

    /// # Errors
    /// The answer has no such field.
    pub fn flag(&mut self) -> Result<bool, String> {
        Ok(self.text()? != "0")
    }

    /// The elements of a list, each as `one` reads it.
    ///
    /// # Errors
    /// The answer has no such list.
    pub fn list<T>(
        &mut self,
        mut one: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
        let n: usize = self.number()?;
        (0..n).map(|_| one(self)).collect()
    }

    /// # Errors
    /// The answer has no such list.
    pub fn texts(&mut self) -> Result<Vec<String>, String> {
        self.list(|a| a.text().map(str::to_owned))
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, Job};

    #[test]
    fn an_answer_reads_what_a_job_writes() {
        let mut job = Job::new("a\n1");
        job.flag(true);
        job.maybe(None);
        job.list(["\u{e9}", ""], Job::text);
        let bytes = job.finish();
        let mut answer = Answer::new(&bytes);
        assert_eq!(answer.text().as_deref(), Ok("a\n1"));
        assert_eq!(answer.flag(), Ok(true));
        assert_eq!(answer.texts(), Ok(vec![]));
        assert_eq!(answer.texts(), Ok(vec!["\u{e9}".to_owned(), String::new()]));
        assert!(answer.text().is_err());
        assert!(Answer::new(b"5\nabc").text().is_err());
        assert!(Answer::new(b"99999999999999999999999\n").text().is_err());
    }
}
