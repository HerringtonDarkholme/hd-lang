//! A REPL session between the builds of its inputs: what each input left, and
//! which of them the next one's build reads. Which inputs a text reaches, and
//! what an input leaves for later ones, hd says (`selfhost/src/modules/session.hd`,
//! `selfhost/src/check/leaves.hd`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{HashSet, SliceSort as _};

use crate::front::{Blobs, BuiltRepl, HeldIface, NO_ROWS, op, r_strs, w_u32s, write_sections};
use crate::{CacheSection, CheckOut, Goal, Packages};

/// The REPL inputs among a run's modules.
pub(crate) struct ReplInputs {
    pub(crate) sorted: Vec<(u32, usize, bool)>,
    pub(crate) built: Option<(u32, u32)>,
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

    pub(crate) fn builds(&self, number: u32) -> bool {
        self.built
            .is_some_and(|(first, last)| (first..=last).contains(&number))
    }
}

/// What the modules a session built so far hold, for the build of its next
/// module ([`Packages::session`]), such as the inputs before a REPL input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub(crate) inputs: BTreeMap<u32, InputEntries>,
    pub(crate) names: BTreeMap<String, Vec<u32>>,
    pub(crate) impls: BTreeSet<u32>,
    pub(crate) linked: Option<crate::wasm::Session>,
}

/// A REPL input's interface, header findings and `check` entry, as its build
/// read or wrote them ([`Session::inputs`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputEntries {
    pub(crate) deps: Vec<u32>,
    pub(crate) providers: Vec<String>,
    pub(crate) lib: bool,
    pub(crate) scope: Vec<String>,
    pub(crate) iface: Option<HeldIface>,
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
        blobs: &Blobs,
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
        blobs: &Blobs,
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
                        blobs.get(b.header_blob).to_vec()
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
