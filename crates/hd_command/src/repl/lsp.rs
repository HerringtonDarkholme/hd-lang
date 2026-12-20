//! Tab completion at the REPL prompt (`cli.repl` line editing) through the
//! language server's analysis (`hd_lsp::analysis::complete`, issue #3265),
//! in process. The line being edited is analyzed as the session's next
//! input, `repl#N`, over the inputs the session keeps and the entries its
//! builds left ([`hd_driver::Session`]), so a name completes from what the
//! checker sees: the earlier inputs' and `src/lib.hd`'s names, the prelude,
//! the line's own locals, and after `.` the receiver's fields and methods
//! or a module's items. Keywords complete from the lexer's table, and at
//! the start of a `:` line the REPL commands complete instead.
//!
//! The session thread updates the analysis after each input and rebuild;
//! the line editor's helper reads it on Tab. Both hold one
//! [`ReplAnalysis`], which keeps its own copy of the package's sources and
//! a check-only copy of the session's entries.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use hd_driver::{EngineTarget, Host, OptLevel};
use hd_syntax::TokenKind as T;

use crate::{Wall, disk};

/// The words that are keywords in every place (the lexer's keyword table),
/// and `use`, which is one in a use declaration.
const KEYWORDS: &[&str] = &[
    "Self", "break", "continue", "dyn", "else", "enum", "false", "fn", "for", "if", "impl", "in",
    "is", "let", "match", "mut", "pass", "pub", "return", "self", "struct", "tests", "trait",
    "true", "type", "use", "while",
];

const COMMANDS: &[&str] = &[":help", ":quit", ":reload"];

/// What the analysis keeps of a session.
struct State {
    /// Where the session started, which its package loads from.
    cwd: PathBuf,
    /// The package's sources, loaded on the first Tab and again after
    /// `:reload` (`loaded`); `None` when they do not load.
    program: Option<disk::Program>,
    loaded: bool,
    target: EngineTarget,
    store: crate::work::Store,
    /// The interfaces the analysis's runs decoded, for the next run.
    session: hd_lsp::Session,
    /// The session's entries, without its linking ABI.
    metadata: hd_driver::Session,
    /// The inputs the session keeps, by number: each one's text, and
    /// whether it joined the session (ended with status 0).
    inputs: BTreeMap<u32, (String, bool)>,
    /// The number the line being edited is analyzed as: after every input
    /// the session has read.
    next: u32,
}

/// The REPL's analysis, shared by the session thread that updates it and
/// the line editor's helper that completes from it. Until the session
/// starts it ([`ReplAnalysis::start`]), only commands and keywords
/// complete.
#[derive(Clone, Default)]
pub(crate) struct ReplAnalysis(Arc<Mutex<Option<State>>>);

impl ReplAnalysis {
    /// Starts the analysis of the session around `cwd`, before its first
    /// input, for a session that builds for `target`.
    pub(crate) fn start(&self, cwd: PathBuf, target: EngineTarget) {
        *self.lock() = Some(State {
            cwd,
            program: None,
            loaded: false,
            target,
            store: crate::disk_store(),
            session: hd_lsp::Session::default(),
            metadata: hd_driver::Session::default(),
            inputs: BTreeMap::new(),
            next: 1,
        });
    }

    fn lock(&self) -> MutexGuard<'_, Option<State>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `f` over the state of a started analysis.
    fn with(&self, f: impl FnOnce(&mut State)) {
        if let Some(state) = self.lock().as_mut() {
            f(state);
        }
    }

    /// Notes input `number`, which the session keeps: its text, whether it
    /// joined, and the entries its build `added` to the session.
    pub(crate) fn add_input(
        &self,
        number: u32,
        text: &str,
        joined: bool,
        added: Option<&hd_driver::Session>,
    ) {
        self.with(|state| {
            state.inputs.insert(number, (text.to_owned(), joined));
            if let Some(added) = added {
                state.metadata.add(added.unlinked());
            }
            state.next = state.next.max(number + 1);
        });
    }

    /// Notes that the session read input `number`, kept or not.
    pub(crate) fn read_input(&self, number: u32) {
        self.with(|state| state.next = state.next.max(number + 1));
    }

    /// Forgets input `number`.
    pub(crate) fn drop_input(&self, number: u32) {
        self.with(|state| {
            state.inputs.remove(&number);
        });
    }

    /// Takes the session's entries after a rebuild.
    pub(crate) fn rebuilt(&self, metadata: &hd_driver::Session) {
        self.with(|state| state.metadata = metadata.unlinked());
    }

    /// Loads the package's sources again (`:reload`), as the session did.
    pub(crate) fn reload(&self) {
        self.with(|state| {
            state.loaded = false;
            state.session = hd_lsp::Session::default();
        });
    }

    /// The candidates for the word before byte `pos` of `line`, and where
    /// that word starts. An empty word completes only after `.`; nothing
    /// completes a word that starts with a digit, or text inside a string
    /// or a comment.
    pub(crate) fn complete(&self, line: &str, pos: usize) -> (usize, Vec<String>) {
        let Some(head) = line.get(..pos) else {
            return (pos, Vec::new());
        };
        if head.trim_start().starts_with(':') {
            let at = head.len() - head.trim_start().len();
            let word = &head[at..];
            if word.contains(char::is_whitespace) {
                return (pos, Vec::new());
            }
            let found = COMMANDS.iter().filter(|c| c.starts_with(word));
            return (at, found.map(|c| (*c).to_owned()).collect());
        }
        let word = head.len()
            - head
                .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
                .len();
        let start = pos - word;
        let prefix = &head[start..];
        let member = head[..start].ends_with('.');
        let starts_name = prefix
            .chars()
            .next()
            .map_or(member, |c| c.is_alphabetic() || c == '_');
        if !starts_name || inside_text(head, start) {
            return (pos, Vec::new());
        }
        let mut found: Vec<String> = self
            .analyze(line, pos)
            .into_iter()
            .filter(|name| name.starts_with(prefix))
            .collect();
        if !member {
            found.extend(
                KEYWORDS
                    .iter()
                    .filter(|w| w.starts_with(prefix))
                    .map(|w| (*w).to_owned()),
            );
        }
        hd_base::SliceSort::sort_stable(&mut found[..]);
        found.dedup();
        (start, found)
    }

    /// The names `hd_lsp::analysis::complete` offers at byte `pos` of
    /// `line`, analyzed as the session's next input; none when the package
    /// does not load or the analysis has not started.
    fn analyze(&self, line: &str, pos: usize) -> Vec<String> {
        let mut guard = self.lock();
        let Some(state) = guard.as_mut() else {
            return Vec::new();
        };
        if !state.loaded {
            state.program = disk::load_session(&state.cwd).ok();
            state.loaded = true;
        }
        let state = &*state;
        let Some(program) = &state.program else {
            return Vec::new();
        };
        let number = state.next;
        let file = hd_project::repl_file(number);
        let mut open: Vec<(String, String)> = state
            .inputs
            .iter()
            .map(|(n, (text, _))| (hd_project::repl_file(*n), text.clone()))
            .collect();
        open.push((file.clone(), closed(line)));
        let failed: Vec<u32> = state
            .inputs
            .iter()
            .filter(|(_, (_, joined))| !joined)
            .map(|(n, _)| *n)
            .collect();
        let clock = Wall(Instant::now());
        let project = hd_lsp::Project {
            host: Host {
                std: program.std,
                render_tir: &[],
                sources: &program.sources,
                store: &state.store,
                clock: &clock,
                executor: crate::executor(),
            },
            package: &program.package,
            packages: hd_driver::Packages {
                target: state.target,
                level: OptLevel::Dev,
                session: Some(&state.metadata),
                inputs_from: Some(number),
                failed_inputs: &failed,
                ..program.packages()
            },
            problems: Vec::new(),
            path_of: &|_| None,
        };
        let Ok(offset) = u32::try_from(pos) else {
            return Vec::new();
        };
        hd_lsp::analysis::complete(&state.session, project, &open, &file, offset).map_or_default(
            |completion| completion.candidates.into_iter().map(|c| c.name).collect(),
        )
    }
}

/// `line` with its open brackets closed at its end, as the input will be
/// once the line is done: a call or a list still being written parses, so
/// its arguments are checked.
fn closed(line: &str) -> String {
    let lexed = hd_syntax::lex(line.as_bytes());
    let tokens = &lexed.tokens;
    let mut open = Vec::new();
    for &kind in &tokens.kind {
        match kind {
            T::LParen => open.push(')'),
            T::LBracket => open.push(']'),
            T::LBrace => open.push('}'),
            T::RParen | T::RBracket | T::RBrace => {
                open.pop();
            }
            _ => {}
        }
    }
    let mut out = line.to_owned();
    out.extend(open.into_iter().rev());
    out
}

/// Whether byte `at` of `line` is inside a string, a character literal or
/// a comment, as the lexer reads the line up to there.
fn inside_text(head: &str, at: usize) -> bool {
    let lexed = hd_syntax::lex(head.as_bytes());
    let tokens = &lexed.tokens;
    let inside = |lo: u32, hi: u32| (lo as usize) < at && at < hi as usize;
    if tokens
        .com_start
        .iter()
        .zip(&tokens.com_end)
        .any(|(&lo, &hi)| {
            // A comment runs to the end of the line, so the cursor at its end is inside.
            (lo as usize) < at && at <= hi as usize
        })
    {
        return true;
    }
    (0..tokens.len()).any(|i| {
        let (lo, hi) = (tokens.start[i], tokens.end[i]);
        if !inside(lo, hi) {
            return false;
        }
        match tokens.kind[i] {
            T::String | T::StrHead | T::StrMid | T::StrTail | T::Char | T::Lifetime => true,
            // An unterminated string is an error token to the end of the line.
            T::Error => head[lo as usize..hi as usize]
                .trim_start_matches(|c: char| c.is_alphabetic())
                .starts_with('"'),
            _ => false,
        }
    })
}
