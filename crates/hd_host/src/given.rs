//! Imports that whoever embeds this host answers itself, call by call, beside the
//! providers that it has: the suites of the compiler give a program the host traits that
//! it declares itself (`selfhost/src/suites/fixtures.hd`).

use std::sync::{PoisonError, RwLock};

use hd_engine::{Caller, Val};

use crate::host::{Host, Ret, Stop, handle, int_arg};
use crate::runtime::reactor::Work;

/// What a call gets.
pub enum Answer {
    /// No result: of a `.start`, that nothing is left to wait for.
    Done,
    /// The encoded result.
    Bytes(Vec<u8>),
    /// The bytes of its one argument, as they are.
    Argument,
    /// Of a `.start`: it is pending until the next poll.
    NextPoll,
    /// Of a `.start`: it never completes, and ends when it is aborted.
    Never,
}

/// Answers a call of an import by its module, its name and its parameters, which a
/// `.finish` has of its `.start`. An error ends the program.
pub type Answers = fn(&str, &str, Vec<i64>) -> Result<Answer, String>;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Import {
    pub(crate) module: &'static str,
    pub(crate) name: &'static str,
}

impl Import {
    pub(crate) fn is_start(&self) -> bool {
        matches!(self.name.rsplit_once('.'), Some((_, "start")))
    }

    pub(crate) fn is_finish(&self) -> bool {
        matches!(self.name.rsplit_once('.'), Some((_, "finish")))
    }
}

struct Given {
    /// Every import that was ever given: an instance keeps its own.
    known: Vec<&'static Import>,
    now: Vec<&'static Import>,
    answers: Option<Answers>,
}

static GIVEN: RwLock<Given> = RwLock::new(Given {
    known: Vec::new(),
    now: Vec::new(),
    answers: None,
});

/// The programs that load from now on have `imports`, each a module and a name, in place of
/// those of the last call, and `answers` has their calls.
///
/// cost: an import that no earlier call had stays in memory.
pub fn give(imports: &[(String, String)], answers: Answers) {
    let mut given = GIVEN.write().unwrap_or_else(PoisonError::into_inner);
    let mut now = Vec::with_capacity(imports.len());
    for (module, name) in imports {
        let known = (given.known.iter()).find(|i| i.module == module && i.name == name);
        now.push(known.copied().unwrap_or_else(|| {
            let import = Box::leak(Box::new(Import {
                module: module.clone().leak(),
                name: name.clone().leak(),
            }));
            given.known.push(import);
            import
        }));
    }
    given.now = now;
    given.answers = Some(answers);
}

pub(crate) fn find(module: &str, name: &str) -> Option<&'static Import> {
    let given = GIVEN.read().unwrap_or_else(PoisonError::into_inner);
    (given.now.iter().copied()).find(|i| i.module == module && i.name == name)
}

pub(crate) fn call(
    import: &'static Import,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    let asked = if import.is_finish() {
        let op = (caller.data_mut().reactor).remove(handle(int_arg(params, 0)?));
        let Some(Work::Given(asked)) = op.map(|op| op.work) else {
            let why = "a finish of an operation that is not pending";
            return Err(Stop::Contract(why.into()).into());
        };
        asked
    } else {
        (0..params.len())
            .map(|i| int_arg(params, i))
            .collect::<hd_engine::Result<_>>()?
    };
    let answers = GIVEN.read().unwrap_or_else(PoisonError::into_inner).answers;
    let answers = answers.ok_or_else(|| Stop::Internal("nobody answers".into()))?;
    let answer = answers(import.module, import.name, asked.clone()).map_err(Stop::Contract)?;
    let waits = import.is_start();
    Ok(match answer {
        Answer::Done if waits => Ret::pair(0, 0),
        Answer::Done => Ret::int(0),
        Answer::Bytes(bytes) => Ret::bytes(bytes),
        Answer::Argument => Ret::bytes(crate::host::bytes(caller, params, 0)?),
        Answer::NextPoll => Ret::pair(1, caller.data_mut().reactor.given(asked, true)),
        Answer::Never => Ret::pair(1, caller.data_mut().reactor.given(asked, false)),
    })
}
