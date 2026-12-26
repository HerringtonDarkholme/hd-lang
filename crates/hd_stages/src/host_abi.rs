//! The host bindings' stage (`selfhost/src/host_abi`), an hd program: the
//! JavaScript glue, the Rust companion and the C header that `hd` writes
//! beside a program whose package has host traits.

use crate::{Front, Given};

/// The job of each kind of text (`selfhost/src/host_abi/jobs.hd`).
const JAVASCRIPT: u8 = 1;
const NATIVE_RUST: u8 = 2;
const C_HEADER: u8 = 3;

/// A running instance of the stage, for every text of a command.
pub struct HostAbi(Box<dyn Front>);

impl HostAbi {
    #[must_use]
    pub fn new(running: Box<dyn Front>) -> HostAbi {
        HostAbi(running)
    }

    /// The JavaScript glue of the encoded `contract`, with the encoded C
    /// tables of its C-bound traits; empty for a contract with no traits.
    ///
    /// # Errors
    /// The contract or the tables are malformed, or the stage failed.
    pub fn javascript(&mut self, contract: &[u8], tables: &[u8]) -> Result<String, String> {
        let mut job = vec![JAVASCRIPT];
        block(&mut job, contract);
        block(&mut job, tables);
        self.text(job)
    }

    /// The Rust companion of the encoded `contract`.
    ///
    /// # Errors
    /// The contract is malformed, or Rust cannot name what it holds, or the
    /// stage failed.
    pub fn native_rust(&mut self, contract: &[u8]) -> Result<String, String> {
        let mut job = vec![NATIVE_RUST];
        block(&mut job, contract);
        self.text(job)
    }

    /// The C header of `package`, whose C-bound `traits` are each a path and
    /// its library, and whose encoded `tables` are in that order.
    ///
    /// # Errors
    /// The tables are malformed, or the stage failed.
    pub fn c_header(
        &mut self,
        package: &str,
        traits: &[(&str, &str)],
        tables: &[u8],
    ) -> Result<String, String> {
        let mut job = vec![C_HEADER];
        block(&mut job, package.as_bytes());
        number(&mut job, traits.len());
        for (path, library) in traits {
            block(&mut job, path.as_bytes());
            block(&mut job, library.as_bytes());
        }
        block(&mut job, tables);
        self.text(job)
    }

    /// cost: one copy of the job in and of the text out, and the
    /// generator's work.
    fn text(&mut self, job: Vec<u8>) -> Result<String, String> {
        let text = answer(&mut *self.0, job, &mut |_| Vec::new())?;
        String::from_utf8(text).map_err(|e| format!("the `host_abi` stage: {e}"))
    }
}

/// What `running` gives in column 1 for `job`, or its reason in column 2.
pub(crate) fn answer(
    running: &mut dyn Front,
    job: Vec<u8>,
    serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<Vec<u8>, String> {
    let given = running.run(job, Given::Unit(Box::default()), serve)?;
    let Given::Unit(columns) = given else {
        unreachable!("ruled out: a job's columns stay the kind it was given");
    };
    let [text, why, ..] = *columns;
    match (text, why) {
        (Some(text), _) => Ok(text),
        (None, Some(why)) => Err(String::from_utf8_lossy(&why).into_owned()),
        (None, None) => Err("the stage gave no column".to_owned()),
    }
}

/// A length, seven bits a byte, low bits first.
pub(crate) fn number(job: &mut Vec<u8>, mut value: usize) {
    while value > 0x7f {
        job.push(value.to_le_bytes()[0] | 0x80);
        value >>= 7;
    }
    job.push(value.to_le_bytes()[0]);
}

/// A length and that many bytes.
pub(crate) fn block(job: &mut Vec<u8>, bytes: &[u8]) {
    number(job, bytes.len());
    job.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests {
    use super::HostAbi;
    use crate::{Front, Given};

    /// Gives column 1 a job of kind 1, and column 2 one of kind 2.
    struct Echo;

    impl Front for Echo {
        fn run(
            &mut self,
            job: Vec<u8>,
            mut given: Given,
            _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<Given, String> {
            if let Given::Unit(columns) = &mut given
                && job[0] != 3
            {
                let column = usize::from(job[0]) - 1;
                columns[column] = Some(job);
            }
            Ok(given)
        }
    }

    #[test]
    fn a_job_frames_its_blocks_and_a_reason_is_an_error() {
        let mut stage = HostAbi::new(Box::new(Echo));
        let long = "x".repeat(200);
        let text = stage.javascript(long.as_bytes(), b"ab");
        let framed = ["\u{1}".as_bytes(), &[200, 1], long.as_bytes(), b"\x02ab"].concat();
        assert_eq!(
            text,
            String::from_utf8(framed).map_err(|e| format!("the `host_abi` stage: {e}"))
        );
        assert_eq!(stage.native_rust(b"no"), Err("\u{2}\u{2}no".to_owned()));
        let header = stage.c_header("p", &[("a", "b")], b"");
        assert_eq!(header, Err("the stage gave no column".to_owned()));
    }
}
