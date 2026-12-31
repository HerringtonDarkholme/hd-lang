//! A REPL session between the builds of its inputs: what each input left, and
//! which of them the next one's build reads. Which inputs a text reaches, and
//! what an input leaves for later ones, hd says (`selfhost/src/modules/session.hd`,
//! `selfhost/src/check/leaves.hd`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{HashSet, SliceSort as _};

use crate::front::{BuiltRepl, HeldIface, NO_ROWS, op, r_strs, w_u32s};
use crate::host::blobs::{BlobArena, write_sections};
use crate::{CacheSection, CheckOut, Goal, Packages};

/// The REPL inputs among a run's modules.
pub(crate) struct ReplInputs {
    /// By number: the module of each, and whether its session holds
    /// `src/lib.hd`, which `selfhost/src/modules/session.hd` decides.
    pub(crate) sorted: Vec<(u32, usize, bool)>,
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
        sorted: Vec<(u32, usize, bool)>,
        packages: &Packages<'_>,
        goal: &Goal,
    ) -> Self {
        let from = packages.inputs_from;
        let built = match goal {
            Goal::ReplInput { input } => Some((from.unwrap_or(*input), *input)),
            _ => None,
        };
        ReplInputs {
            sorted,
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
    /// (`selfhost/src/modules/session.hd`) instead of nesting every earlier
    /// input's scope.
    pub(crate) names: BTreeMap<String, Vec<u32>>,
    /// The inputs that declare an implementation, which a later input
    /// reaches without naming it (method calls, operators, coherence).
    pub(crate) impls: BTreeSet<u32>,
    /// Private linking ABI for initialized REPL modules; absent in what a
    /// build adds without linking.
    pub(crate) linked: Option<crate::wasm::Session>,
}

/// A REPL input's interface, header findings and `check` entry, as its build
/// read or wrote them ([`Session::inputs`]). An input's entries never change
/// in its session: its text, `src/lib.hd` and the inputs before it are fixed
/// until a rebuild starts a new one.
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
    /// brings in with `use` (its top-level names), which a completion
    /// offers ([`crate::ide`]).
    pub(crate) scope: Vec<String>,
    pub(crate) iface: Option<HeldIface>,
    /// What its uses report.
    pub(crate) header: Option<Vec<u8>>,
    pub(crate) check: Option<crate::Entry>,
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

    /// Answers binary `OP_SESSION` queries lazily so REPL sessions with many
    /// inputs stay O(reached inputs). Returns `Err(sub)` for an unknown
    /// sub-opcode so the host stops the run as a stage bug.
    pub(crate) fn serve(
        session: Option<&Session>,
        failed: &[u32],
        blobs: &BlobArena,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, u8> {
        let mut w = Writer::default();
        match r.u8() {
            op::SESS_BINDS => w_u32s(
                &mut w,
                session
                    .and_then(|s| s.names.get(r.str()))
                    .map_or(&[], Vec::as_slice),
            ),
            op::SESS_HELD => {
                for _ in 0..r.count() {
                    let kept = session.and_then(|s| s.inputs.get(&r.u32()));
                    w.u8(u8::from(kept.is_some()));
                    if let Some(k) = kept {
                        w.u8(u8::from(k.lib));
                        w.len_of(&k.providers);
                        for p in &k.providers {
                            w.str(p);
                        }
                    }
                }
            }
            op::SESS_BEFORE => {
                let last = session.and_then(|s| s.inputs.range(..r.u32()).next_back());
                w.u8(u8::from(last.is_some()));
                if let Some((n, k)) = last {
                    w.u32(*n);
                    w.u8(u8::from(k.lib));
                }
            }
            op::SESS_IMPLEMENTS => {
                let impls: Vec<u32> = session.iter().flat_map(|s| &s.impls).copied().collect();
                w_u32s(&mut w, &impls);
            }
            op::SESS_NEEDS => {
                for _ in 0..r.count() {
                    let deps = session
                        .and_then(|s| s.inputs.get(&r.u32()))
                        .map_or(&[][..], |k| &k.deps);
                    w_u32s(&mut w, deps);
                }
            }
            op::SESS_KEPT_INPUT => {
                let kept = session.and_then(|s| s.inputs.get(&r.u32()));
                let Some((Some(iface), Some(header), Some(check))) =
                    kept.map(|k| (&k.iface, &k.header, &k.check))
                else {
                    return Ok(vec![0]);
                };
                w.u8(1);
                w.hash(iface.deep);
                w.u8(u8::from(iface.loose));
                write_sections(&mut w, blobs, iface.sections.iter().cloned(), 0x0002);
                let broken = if iface.broken == NO_ROWS {
                    0
                } else {
                    blobs.push_bytes(&iface.broken)
                };
                w.u32(broken);
                w.blob(iface.digest());
                write_sections(
                    &mut w,
                    blobs,
                    [CacheSection::whole(Arc::from(header.as_slice()))],
                    0x0001,
                );
                write_sections(&mut w, blobs, check.iter().cloned(), 0x0053);
            }
            op::SESS_LINES => {
                let n = r.u32();
                let bad: HashSet<u32> = failed.iter().copied().collect();
                let mut out = String::new();
                for (_, e) in session
                    .into_iter()
                    .flat_map(|s| s.inputs.range(..n))
                    .filter(|(k, _)| !bad.contains(*k))
                {
                    for name in &e.scope {
                        out.push_str(name);
                        out.push('\n');
                    }
                }
                return Ok(out.into_bytes());
            }
            other => return Err(other),
        }
        Ok(w.bytes)
    }

    /// Decodes precomputed REPL leaves (`selfhost/src/check/leaves.hd`).
    pub(crate) fn decode_leaves(
        bytes: &[u8],
        built: &BTreeMap<u32, BuiltRepl>,
        ifaces: &[Option<HeldIface>],
        checks: &[Option<CheckOut>],
        blobs: &BlobArena,
    ) -> Option<Session> {
        let (mut r, mut out) = (Reader::new(bytes), Session::default());
        for _ in 0..r.count() {
            let (number, lib) = (r.u32(), r.u8() != 0);
            let deps = (0..r.count()).map(|_| r.u32()).collect();
            let (providers, scope) = (r_strs(&mut r), r_strs(&mut r));
            for name in r_strs(&mut r) {
                out.names.entry(name).or_default().push(number);
            }
            if r.u8() != 0 {
                out.impls.insert(number);
            }
            let (iface, header, check) = match built.get(&number) {
                Some(&b) => (
                    b.unit.and_then(|u| ifaces.get(u)?.clone()),
                    Some(if b.header_blob == 0 {
                        NO_ROWS.to_vec()
                    } else {
                        blobs.get(b.header_blob).ok()?.as_bytes().to_vec()
                    }),
                    b.module
                        .and_then(|m| checks.get(m)?.as_ref().map(|c| Arc::clone(&c.sections))),
                ),
                None => (None, None, None),
            };
            out.inputs.insert(
                number,
                InputEntries {
                    deps,
                    providers,
                    lib,
                    scope,
                    iface,
                    header,
                    check,
                },
            );
        }
        (r.ok() && r.at_end()).then_some(out)
    }
}
