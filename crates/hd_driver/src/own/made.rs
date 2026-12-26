//! The store's part in owning the bodies that the compiler writes and no
//! item and no instance has (`pkg.program.fact_folds`): those for an
//! intrinsic at one type (`is_copy`, a `dbg` body) and those collection
//! builds (a function reference's call body, a dispatcher). A dev build keeps
//! each owned form as it keeps an instance's (#3384); a release build's hold
//! what its callees' summaries say, and are kept nowhere.
//!
//! An entry holds what the passes read, as an item's does
//! ([`Run::store_owned`]).
//!
//! Cost: linear in the bodies, with one store probe for each.

use hd_base::Hash128;
use hd_base::stable::StableHasher;
use hd_cache::EntryKind;
use hd_opt::steps::Step;
use hd_tir::Body;
use hd_types::TyList;

use super::super::{CacheSection, Env, Run, lock};
use super::{Node, Reads};

/// Where the owned form of a written body is kept.
pub(crate) struct Place {
    node: Node,
    key: Hash128,
    /// The paths that the body names.
    names: Vec<Hash128>,
    /// The form an earlier build kept, where this one makes each form again
    /// to compare the two.
    kept: Option<CacheSection>,
}

impl Env<'_> {
    /// The owned form that an earlier build kept of `wire`, a body written
    /// for `node`, while what its passes read is unchanged, or else where to
    /// keep it. `None` for bytes that do not read.
    pub(crate) fn kept_written(&self, node: Node, wire: &[u8]) -> Option<Result<Body, Place>> {
        let (run, p) = (self.run, self.p);
        let key = run.written_key(self, node, wire)?;
        let sections = run.fetch(EntryKind::Owned, key);
        let kept = sections.and_then(|sections| {
            let [owned, reads] = <[_; 2]>::try_from(sections).ok()?;
            let unchanged = self.unchanged_reads(&reads);
            let (body, _) = Body::read(&owned, run.tables(), &[]).filter(|_| unchanged)?;
            run.keep_written_scans(p, node, key, [&owned, &reads], &body);
            Some((body, owned))
        });
        run.count_lookup(EntryKind::Owned, kept.is_some());
        if let Some((body, _)) = &kept {
            run.verify_taken(p, body);
        }
        let kept = match kept {
            Some((body, _)) if !run.verifies_cache_hits() => return Some(Ok(body)),
            kept => kept.map(|(_, owned)| owned),
        };
        Some(Err(Place {
            node,
            key,
            names: hd_tir::body::path_hashes(wire)?,
            kept,
        }))
    }

    /// Keeps `wire`, the owned form of the body that `at` is the place of,
    /// with the bodies its passes read and the declarations that they, the
    /// body and the form name; gives it as it reads.
    pub(crate) fn store_written(&self, at: &Place, reads: Reads, wire: &[u8]) -> Option<Body> {
        let (run, p) = (self.run, self.p);
        let (body, _) = Body::read(wire, run.tables(), &[])?;
        if let Some(kept) = &at.kept {
            // A form made again to be compared is no work the build needed,
            // so it is not counted.
            if **kept != *wire {
                run.stale(p, "owned form", at.node);
            }
            return Some(body);
        }
        if run.gates.runs(Step::VerifyElaborated) {
            lock(&run.counters).elaborated_verified += 1;
        }
        let mut names = hd_tir::body::path_hashes(wire)?;
        names.extend_from_slice(&at.names);
        if let Some(reads) = run.reads_with_decls(p, &[at.node], reads, &names) {
            let sections: [&[u8]; 2] = [wire, &reads];
            run.put(EntryKind::Owned, at.key, &sections);
            run.keep_written_scans(p, at.node, at.key, sections, &body);
        }
        Some(body)
    }
}

impl Run<'_> {
    /// The key of the owned form of `wire`, a body written for `n`: the body
    /// itself, and what the passes are told of its item.
    fn written_key(&self, env: &Env<'_>, n: Node, wire: &[u8]) -> Option<Hash128> {
        let mut k = StableHasher::new("owned-written-body-v3");
        self.hash_run_settings(&mut k);
        k.u8(u8::from(env.entry_root(n.0)));
        let source = self.lazy_body(env.p, n.0);
        let package = (source.and_then(|b| b.wire.as_ref()))
            .map(|(m, ..)| usize::from(self.table.modules[*m].package));
        k.u8(u8::from(package.is_some_and(|at| self.fetched[at])));
        k.len(wire.len());
        k.bytes(wire);
        let args = if n.1 == TyList::EMPTY {
            &[]
        } else {
            self.pool.list_items(n.1)
        };
        k.len(args.len());
        for &ty in args {
            k.hash(self.type_content(ty)?);
        }
        Some(k.finish())
    }
}
