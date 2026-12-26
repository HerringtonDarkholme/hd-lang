//! The owned forms of the bodies that no item and no instance has: those the
//! compiler writes for an intrinsic at one type (`is_copy`, a `dbg` body)
//! and those collection builds (a function reference's call body, a
//! dispatcher). A dev build keeps each in the store as it keeps an
//! instance's (#3384), so a rebuild writes such a body again and runs the
//! ownership passes on none that is as it was.
//!
//! The key holds the body itself, as its writer gave it: what the writer
//! read to make it needs no record. The entry holds what the passes read,
//! as an item's does ([`Run::store_owned`]).
//!
//! Precedent: rustc's `mir_shims` is a query like any other, so the glue it
//! writes for a type is keyed by the type and taken from the last build.
//!
//! Cost: linear in the bodies, with one store probe for each.

use hd_base::stable::StableHasher;
use hd_base::{Hash128, PathId};
use hd_cache::EntryKind;
use hd_mono::layout::{KeyArg, Sub, instance_key};
use hd_tir::ir::Body;
use hd_tir::wire::{read_body_knowing, write_body_knowing};
use hd_types::TyList;

use super::super::{CacheSection, Env, ProgramTables, Run, StageResult, lock};
use super::{Marking, Member, Settling, one, reading};

/// Where a written body's owned form is kept, and the paths the body names.
struct Place {
    key: Hash128,
    names: Vec<PathId>,
}

impl Env<'_> {
    /// A body collection makes for the types `about` (a `dbg` body, a
    /// function reference's call), after the ownership passes. Its places are
    /// rooted at their locals first, as the checker roots its bodies'
    /// (`hd_tir::ir::root_places`).
    pub(crate) fn owned_generated(
        &self,
        mut body: Body,
        about: TyList,
        marking: Marking,
    ) -> StageResult<Body> {
        // A generated body is built at its concrete type and gets no
        // `pkg.mono.instance.instantiate`, so a trait call it chose through a bound,
        // as a list literal's builder calls, is chosen at its closed
        // receiver here, as `fold_and_inline` chooses a plain body's.
        hd_tir::inline::rechoose(&mut body, &|t, s, a| Env::select_choice(self, t, s, a));
        Self::root(&mut body);
        let bodies = [body];
        // The passes read what a callee's summary lends, so it is owned
        // before them, as the walk owns every other body's callees.
        if self.run.summarizes() {
            self.own_callees(&self.callees_of(&bodies)?);
        }
        let [body] = bodies;
        let settling = Settling {
            marking,
            lent: false,
            silent: false,
        };
        let member = Member {
            body,
            args: TyList::EMPTY,
            settling,
            told: false,
        };
        self.owned_written(&member, about)
    }

    /// `member`, a body made for the types `about`, after the ownership
    /// passes, or as the store has it.
    fn owned_written(&self, member: &Member, about: TyList) -> StageResult<Body> {
        let (run, p) = (self.run, self.p);
        let place = run.written_place(p, member, about);
        let kept = (place.as_ref()).and_then(|at| run.stored_written(p, at.key, about));
        if place.is_some() {
            run.count_lookup(EntryKind::Owned, kept.is_some());
        }
        if let Some((body, _)) = &kept {
            run.verify_taken(p, body);
        }
        let kept = match kept {
            Some((body, _)) if !run.verifies_cache_hits() => return Ok(body),
            kept => kept,
        };
        let members = std::slice::from_ref(member);
        // A kept form's passes run again to be compared alone, which is no
        // work the build needed, so they are not counted.
        let (made, reads) = reading(|| {
            one(if kept.is_some() {
                self.own_in_stage(members, false)
            } else {
                self.own_passes(members, false)
            }?)
        });
        let made = made?.body;
        let Some(at) = place else {
            lock(&run.counters).uncached_owned += 1;
            return Ok(made);
        };
        match kept {
            None => {
                run.store_written(p, &at, about, &made, reads);
            }
            Some((_, wire)) => {
                let known = run.pool.list_items(about);
                let again = write_body_knowing(&made, &run.pool, &run.paths, &run.syms, known)?.0;
                if again != *wire {
                    run.stale(p, "owned form", (made.item, about));
                }
            }
        }
        Ok(made)
    }
}

impl Run<'_> {
    /// Where `member`'s owned form is kept: `None` in a release build, whose
    /// passes read the callees' summaries, and for a body with no wire form.
    fn written_place(&self, p: &ProgramTables, member: &Member, about: TyList) -> Option<Place> {
        if self.summarizes() {
            return None;
        }
        let body = &member.body;
        let (wire, names) = write_body_knowing(
            body,
            &self.pool,
            &self.paths,
            &self.syms,
            self.pool.list_items(about),
        )
        .ok()?;
        let mut k = StableHasher::new("owned-written-body-v1");
        self.hash_run_settings(&mut k);
        k.u8(member.settling.marking as u8);
        let roots = self.entry_roots.get();
        k.u8(u8::from(
            roots.is_some_and(|roots| roots.contains(&body.item)),
        ));
        let source = self.lazy_body(p, body.item);
        let package = (source.and_then(|b| b.wire.as_ref()))
            .map(|(m, ..)| usize::from(self.table.modules[*m].package));
        k.u8(u8::from(package.is_some_and(|at| self.fetched[at])));
        k.len(wire.len());
        k.bytes(&wire);
        // The bytes name the types of `about` by position.
        let args: Vec<_> = (self.pool.list_items(about).iter())
            .map(|&t| KeyArg::Canon(t))
            .collect();
        let paths = self.names();
        k.hash(instance_key(
            &self.pool,
            &|d| paths.path_hash(d),
            &mut lock(&self.own_canons),
            body.item,
            Sub::Body(0),
            &args,
        ));
        Some(Place {
            key: k.finish(),
            names,
        })
    }

    /// The owned form the store has under `key`, and its bytes, while what
    /// the passes read is unchanged.
    fn stored_written(
        &self,
        p: &ProgramTables,
        key: Hash128,
        about: TyList,
    ) -> Option<(Body, CacheSection)> {
        let sections = self.fetch(EntryKind::Owned, key)?;
        let [wire, reads, decls, bodies] = <[_; 4]>::try_from(sections).ok()?;
        self.reads_unchanged(p, [&reads, &decls, &bodies])?;
        let known = self.pool.list_items(about);
        let (body, _) = read_body_knowing(&wire, &self.pool, &self.paths, &self.syms, known)?;
        let n = (body.item, about);
        self.keep_written_scans(p, n, key, [&wire, &reads, &decls, &bodies], &body);
        Some((body, wire))
    }

    /// Stores `made`, the owned form of the body `at` was made from, with
    /// the bodies its passes read and the declarations that they, the body
    /// and the form name. `None` when nothing is stored.
    fn store_written(
        &self,
        p: &ProgramTables,
        at: &Place,
        about: TyList,
        made: &Body,
        mut reads: Vec<hd_base::DefId>,
    ) -> Option<()> {
        // The body is not its item's own, so a read of that one counts.
        let rows = self.read_rows(p, hd_base::DefId::NONE, &mut reads);
        let known = self.pool.list_items(about);
        let (wire, mut names) =
            write_body_knowing(made, &self.pool, &self.paths, &self.syms, known).ok()?;
        names.extend_from_slice(&at.names);
        let nodes = [(made.item, about)];
        let [decls, bodies] = self
            .decl_rows(p, &nodes, &reads, &self.path_hashes(&names))?
            .sections();
        let sections: [&[u8]; 4] = [&wire, &rows, &decls, &bodies];
        self.put(EntryKind::Owned, at.key, &sections);
        self.keep_written_scans(p, nodes[0], at.key, sections, made);
        Some(())
    }
}
