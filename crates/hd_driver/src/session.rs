//! A REPL session between the builds of its inputs: what each input left, and
//! which of them the next one's build lists. Which inputs a text reaches, and
//! what an input leaves for later ones, hd says (`selfhost/src/modules/session.hd`,
//! `selfhost/src/check/leaves.hd`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashSet};
use hd_project::{SourceEntry, SourceSet};
use hd_tir::u32_of;

use crate::front::HeldIface;
use crate::{Goal, Packages, Run, lock, selfhost};
use hd_base::{SliceSort as _, Stage};

/// The REPL inputs among a run's modules.
pub(crate) struct ReplInputs {
    /// By number: the module of each, and whether its session holds
    /// `src/lib.hd`, which `selfhost/src/modules/session.hd` decides.
    pub(crate) sorted: Vec<(u32, usize, bool)>,
    /// The failed inputs ([`Packages::failed_inputs`]), listed here or not,
    /// which no later input sees.
    pub(crate) failed: HashSet<u32>,
    /// Each module's number, if it is an input.
    pub(crate) numbers: Vec<Option<u32>>,
    /// The numbers of the inputs this run builds, from the first to the
    /// goal's input ([`Packages::inputs_from`]); `None` for every other
    /// goal.
    pub(crate) built: Option<(u32, u32)>,
    /// Whether the run builds them as one module of several inputs, with
    /// numbered entry exports ([`Packages::inputs_from`]).
    pub(crate) joined: bool,
}

impl ReplInputs {
    pub(crate) fn new(
        modules: usize,
        sorted: Vec<(u32, usize, bool)>,
        packages: &Packages<'_>,
        goal: &Goal,
    ) -> Self {
        let mut numbers = vec![None; modules];
        for (number, m, _) in &sorted {
            numbers[*m] = Some(*number);
        }
        let from = packages.inputs_from;
        let built = match goal {
            Goal::ReplInput { input } => Some((from.unwrap_or(*input), *input)),
            _ => None,
        };
        ReplInputs {
            sorted,
            failed: packages.failed_inputs.iter().copied().collect(),
            numbers,
            built,
            joined: built.is_some() && from.is_some(),
        }
    }

    /// Whether the run builds input `number` ([`ReplInputs::built`]).
    pub(crate) fn builds(&self, number: u32) -> bool {
        self.built
            .is_some_and(|(first, last)| (first..=last).contains(&number))
    }
}

/// What the modules a session built so far hold, for the build of its next
/// module ([`Packages::session`]), such as the inputs before a REPL input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// Each REPL input's entries, by number. The build of a later input
    /// reads an earlier input here instead of computing its keys over the
    /// inputs before it and reading the store, so it does not redo the
    /// session's earlier inputs (docs/compiler/live-execution.md).
    pub(crate) inputs: BTreeMap<u32, InputEntries>,
    /// Each name an input brings into the session scope, with the numbers
    /// of the inputs that bring it in, ascending: the session's name
    /// table, which a later input's build resolves its identifiers in
    /// ([`Session::reach`]) instead of nesting every earlier input's scope.
    pub(crate) names: BTreeMap<String, Vec<u32>>,
    /// The inputs that declare an implementation, which a later input
    /// reaches without naming it (method calls, operators, coherence).
    pub(crate) impls: BTreeSet<u32>,
    /// Private linking ABI for initialized REPL modules; absent in what a
    /// build adds without linking.
    pub(crate) linked: Option<hd_wasm::Session>,
}

/// A REPL input's interface, header findings and `check` entry, as its build read or wrote them ([`Session::inputs`]). An
/// input's entries never change in its session: its text, `src/lib.hd`
/// and the inputs before it are fixed until a rebuild starts a new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputEntries {
    /// The earlier inputs a build that reads this one needs too: those its
    /// interface mentions, those that declare its bindings' types, and,
    /// when it declares code or types a later build may instantiate or lay
    /// out, those its identifiers name. A binding's initializer is not
    /// among them: it ran in its own input's build.
    pub(crate) deps: Vec<u32>,
    /// A binding can outlive the input that imported its type. Retain
    /// the defining module for method lookup, without rerunning the initializer.
    pub(crate) providers: Vec<String>,
    /// Whether its session holds `src/lib.hd` (`cli.repl.package.lib`).
    pub(crate) lib: bool,
    /// The names it binds in the session's scope: what it declares and
    /// brings in with `use` (its top-level names), which a
    /// completion offers ([`crate::ide`]).
    pub(crate) scope: Vec<String>,
    pub(crate) iface: Option<HeldIface>,
    /// What its uses report.
    pub(crate) header: Option<Vec<u8>>,
    pub(crate) check: Option<Vec<Vec<u8>>>,
}

impl Session {
    /// Starts compilation of initialized base/extension REPL modules.
    #[must_use]
    pub fn linked() -> Session {
        Session {
            linked: Some(hd_wasm::Session::default()),
            ..Session::default()
        }
    }

    /// Adds cached source/check entries from an input.
    pub fn add(&mut self, added: Session) {
        self.inputs.extend(added.inputs);
        for (name, numbers) in added.names {
            let at = self.names.entry(name).or_default();
            at.extend(numbers);
            at.sort_stable();
            at.dedup();
        }
        self.impls.extend(added.impls);
        if added.linked.is_some() {
            self.linked = added.linked;
        }
    }

    /// The earlier inputs the build of input `number`, of text `text`, reads
    /// (`selfhost/src/modules/session.hd`), none of them `failed`.
    /// Cost: one lexing of `text`, a lookup per name it reads, and the inputs
    /// reached with what they need.
    ///
    /// # Errors
    /// The stage that says so failed.
    pub fn reach(&self, number: u32, text: &str, failed: &[u32]) -> Result<Vec<u32>, String> {
        let mut job = Writer::default();
        job.u8(b's');
        job.u32(number);
        numbers(&mut job, failed.iter().copied());
        job.str(text);
        let answer = hd_syntax::modules(&job.bytes, &mut |asked| {
            let mut w = Writer::default();
            if let Some(names) = asked.strip_prefix(b"binds") {
                let mut names = Reader::new(names);
                for _ in 0..names.count() {
                    self.binds(&mut w, names.str());
                }
            } else if let Some(inputs) = asked.strip_prefix(b"needs") {
                let mut inputs = Reader::new(inputs);
                for _ in 0..inputs.count() {
                    let entries = self.inputs.get(&inputs.u32());
                    let needs = entries.map_or(&[][..], |entries| &entries.deps);
                    numbers(&mut w, needs.iter().copied());
                }
            } else {
                numbers(&mut w, self.impls.iter().copied());
            }
            w.bytes
        })?;
        let mut r = Reader::new(&answer);
        let found = (0..r.count()).map(|_| r.u32()).collect();
        if r.ok() && r.at_end() {
            Ok(found)
        } else {
            Err("the `lex` stage's answer about a session does not read".to_owned())
        }
    }

    /// The inputs that bring `name` in.
    fn binds(&self, w: &mut Writer, name: &str) {
        let inputs = self.names.get(name).map_or(&[][..], Vec::as_slice);
        numbers(w, inputs.iter().copied());
    }
}

fn numbers(w: &mut Writer, of: impl ExactSizeIterator<Item = u32>) {
    w.u32(u32_of(of.len()));
    of.for_each(|number| w.u32(number));
}

impl Run<'_> {
    /// The answer to `binds NAME` of [`Run::leaves`]: the inputs that the
    /// session keeps and that bring the name in.
    pub(crate) fn session_binds(&self, name: &str) -> Vec<u8> {
        let mut w = Writer::default();
        match self.session {
            Some(session) => session.binds(&mut w, name),
            None => w.u32(0),
        }
        w.bytes
    }

    /// What the inputs that this run built bring into the session, with
    /// `linked`, the session's module (`selfhost/src/check/leaves.hd`).
    pub(crate) fn leaves(&self, linked: hd_wasm::Session) -> Option<Session> {
        let mut inputs = std::mem::take(&mut *lock(&self.input_entries));
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"leaves\n");
        job.u32(u32_of(inputs.len()));
        for (number, entries) in &inputs {
            job.u32(*number);
            job.blob(entries.iface.as_ref().map_or(&[][..], HeldIface::digest));
        }
        numbers(&mut job, self.repl_inputs.failed.iter().copied());
        let made = self.package_job("leaves", job.bytes);
        let made = self.stage(Stage::PackageResult, made)?;
        let mut r = Reader::new(&made);
        let mut out = Session {
            linked: Some(linked),
            ..Session::default()
        };
        let texts = |r: &mut Reader<'_>| -> Vec<String> {
            (0..r.count()).map(|_| r.str().to_owned()).collect()
        };
        for _ in 0..r.count() {
            let number = r.u32();
            let entries = inputs.entry(number).or_default();
            entries.lib = r.u8() != 0;
            entries.deps = (0..r.count()).map(|_| r.u32()).collect();
            entries.providers = texts(&mut r);
            entries.scope = texts(&mut r);
            for name in texts(&mut r) {
                out.names.entry(name).or_default().push(number);
            }
            if r.u8() != 0 {
                out.impls.insert(number);
            }
        }
        out.inputs = inputs;
        if !(r.ok() && r.at_end()) {
            let bug = selfhost::resolve_bug("the session", "what its inputs leave does not read");
            return self.stage::<Session>(Stage::PackageResult, Err(bug));
        }
        Some(out)
    }
}

/// A REPL session's source set as one input's build lists it: every file
/// but the inputs other than `input` and those it reaches.
pub(crate) struct SessionView<'a> {
    pub(crate) inner: &'a dyn SourceSet,
    pub(crate) input: u32,
    pub(crate) reach: Vec<u32>,
}

impl SourceSet for SessionView<'_> {
    fn list(&self) -> Vec<SourceEntry> {
        let mut files = self.inner.list();
        files.retain(|e| {
            hd_project::repl_input(&e.path)
                .is_none_or(|n| n == self.input || self.reach.contains(&n))
        });
        files
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.inner.read(path)
    }
    fn precomputed_skim(&self, path: &str) -> Option<Arc<hd_syntax::FileSkim>> {
        self.inner.precomputed_skim(path)
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        self.inner.text(path)
    }
    fn identity(&self) -> Option<Hash128> {
        self.inner.identity()
    }
    fn partial(&self) -> bool {
        true
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        self.inner.detach()
    }
}
