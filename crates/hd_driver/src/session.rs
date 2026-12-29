//! A REPL session between the builds of its inputs: what each input left, and
//! which of them the next one's build reads. Which inputs a text reaches, and
//! what an input leaves for later ones, hd says (`selfhost/src/modules/session.hd`,
//! `selfhost/src/check/leaves.hd`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::tir::u32_of;
use hd_base::HashSet;
use hd_base::wire::{Reader, Writer};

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
    /// (`selfhost/src/modules/session.hd`) instead of nesting every earlier input's scope.
    pub(crate) names: BTreeMap<String, Vec<u32>>,
    /// The inputs that declare an implementation, which a later input
    /// reaches without naming it (method calls, operators, coherence).
    pub(crate) impls: BTreeSet<u32>,
    /// Private linking ABI for initialized REPL modules; absent in what a
    /// build adds without linking.
    pub(crate) linked: Option<crate::wasm::Session>,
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
    pub(crate) check: Option<Arc<[u8]>>,
}

impl Session {
    /// Starts compilation of initialized base/extension REPL modules.
    #[must_use]
    pub fn linked() -> Session {
        Session {
            linked: Some(crate::wasm::Session::default()),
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

    /// Answers `what` (`binds`, `held`, `before`, `implements`, `needs`) about
    /// `of` from `session` (or an empty session when `None`).
    /// Cost: one lookup per requested input/name.
    pub(crate) fn answer(session: Option<&Session>, what: &str, of: &str) -> Vec<u8> {
        let mut w = Writer::default();
        let ids = || of.split(' ').filter_map(|n| n.parse::<u32>().ok());
        match what {
            "binds" => {
                let list = session
                    .and_then(|s| s.names.get(of))
                    .map_or(&[][..], Vec::as_slice);
                numbers(&mut w, list.iter().copied());
            }
            "held" => {
                for n in ids() {
                    let kept = session.and_then(|s| s.inputs.get(&n));
                    w.u8(u8::from(kept.is_some()));
                    if let Some(kept) = kept {
                        w.u8(u8::from(kept.lib));
                        w.len_of(&kept.providers);
                        for p in &kept.providers {
                            w.str(p);
                        }
                    }
                }
            }
            "before" => {
                let last = ids()
                    .next()
                    .and_then(|n| session?.inputs.range(..n).next_back());
                w.u8(u8::from(last.is_some()));
                if let Some((n, kept)) = last {
                    w.u32(*n);
                    w.u8(u8::from(kept.lib));
                }
            }
            "implements" => {
                let impls: Vec<u32> = session.iter().flat_map(|s| &s.impls).copied().collect();
                numbers(&mut w, impls.into_iter());
            }
            "needs" => {
                for n in ids() {
                    let needs = session
                        .and_then(|s| s.inputs.get(&n))
                        .map_or(&[][..], |k| &k.deps);
                    numbers(&mut w, needs.iter().copied());
                }
            }
            _ => return Vec::new(),
        }
        w.bytes
    }
}

fn numbers(w: &mut Writer, of: impl ExactSizeIterator<Item = u32>) {
    w.u32(u32_of(of.len()));
    of.for_each(|number| w.u32(number));
}

impl Run<'_> {
    /// What the inputs that this run built bring into the session, with
    /// `linked`, the session's module (`selfhost/src/check/leaves.hd`).
    pub(crate) fn leaves(&self, linked: crate::wasm::Session) -> Option<Session> {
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
