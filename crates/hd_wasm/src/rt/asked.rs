//! What the linker written in hd is asked of the program's entry
//! (`Asked` of `selfhost/src/emit/rt/start.hd`): the roots its host runs, the
//! keys of their rows, each with its provider's vtable, and the runtime's
//! functions. The linker makes the exports.
//!
//! cost: linear in the entry, one provider for each distinct key of its rows.

use hd_base::{DefId, Hash128, HashMap, StageResult};
use hd_types::{Ty, TyList};

use super::{RootProvider, program_keys, root_provider};
use crate::module::Module;
use crate::module::wire::{Out, Wire};
use crate::{Entry, Input, Runtime};

/// Each root's row, as numbers among the keys, and its result's values.
type Root = (Vec<u32>, Vec<hd_layout::Val>);

/// Writes the entry's section of `input`'s link. Its providers' vtables go
/// into `m`, whose numbers the section names, and the count shims that these
/// ask for into `m`'s queue.
pub(crate) fn put(input: &Input<'_>, m: &mut Module, o: &mut Out) -> StageResult<()> {
    let mut roots = Vec::new();
    match &input.entry {
        Entry::Main {
            main, worker, step, ..
        } => {
            roots.push(*main);
            roots.extend(worker.iter().chain(step).map(|(def, _)| *def));
        }
        Entry::Scenario { main, .. } => roots.push(*main),
        Entry::Script { init, .. } => roots.push(*init),
        Entry::Tests { cases, step, .. } => {
            roots.extend(cases.iter().map(|(def, _, _)| *def));
            roots.extend(step.iter().map(|(def, _)| *def));
        }
        Entry::Inputs(inputs) => roots.extend(inputs.iter().map(|i| i.init)),
        Entry::Fixture { .. } => {}
    }
    // A program that runs steps names its keys, and its roots record their
    // providers' supertraits, which `root_provider` reads this for.
    if let Entry::Main { step: Some(_), .. } | Entry::Tests { step: Some(_), .. } = &input.entry {
        m.step_keys = Some(program_keys(input));
    }
    let mut keys = Keys::default();
    let roots = roots
        .into_iter()
        .map(|def| root(input, m, def, &mut keys))
        .collect::<StageResult<Vec<_>>>()?;
    // The count shims come with the units: the entry asks for none itself.
    0u32.put(o);
    runtime(&input.runtime, o);
    #[cfg(feature = "checked-report")]
    m.allocation_kind_reporting.put(o);
    #[cfg(not(feature = "checked-report"))]
    false.put(o);
    entry(&input.entry, o);
    roots.put(o);
    o.w.len_of(&keys.providers);
    for p in &keys.providers {
        p.key.put(o);
        p.supers.put(o);
        // Its table is one of the program's (`crate::module::request`).
        // ruled out: a table's number past u32; each has code in the module.
        u32::try_from(p.vtable).unwrap_or(u32::MAX).put(o);
        p.wrap.put(o);
        p.owned.put(o);
    }
    m.step_keys.put(o);
    Ok(())
}

#[derive(Default)]
struct Keys {
    at: HashMap<Ty, u32>,
    providers: Vec<RootProvider>,
}

fn root(input: &Input<'_>, m: &mut Module, def: DefId, keys: &mut Keys) -> StageResult<Root> {
    let mut row = Vec::new();
    for k in input.env.row_keys(def, TyList::EMPTY) {
        let at = if let Some(&at) = keys.at.get(&k) {
            at
        } else {
            // ruled out: a key's number past u32; each is a type of the pool.
            let at = u32::try_from(keys.providers.len()).unwrap_or(u32::MAX);
            keys.providers.push(root_provider(input, m, k)?);
            keys.at.insert(k, at);
            at
        };
        row.push(at);
    }
    let ret = input.env.ret(def).unwrap_or(Ty::VOID);
    Ok((row, crate::layout::vals(input.pool, input.env, ret)?))
}

fn runtime(r: &Runtime, o: &mut Out) {
    let keys = [
        r.alloc,
        r.free,
        r.retain,
        r.release,
        r.retain_known,
        r.release_known,
        r.block_of,
        r.block_bytes,
        r.cycle.collect,
        r.cycle.adopt_deferred,
        r.cycle.due,
        r.cycle.opaque,
        r.cycle.visit,
        r.cycle.release,
        r.acyclic.free,
        r.acyclic.release,
        r.acyclic.release_known,
        r.small.metadata,
        r.small.alloc,
    ];
    keys.put(o);
    let checked = r.checked.map(|c| {
        let report = c.report.map(|report| {
            let pairs = report.count_audit;
            [
                report.collected,
                report.pointer,
                report.length,
                pairs.pointer,
                pairs.length,
            ]
        });
        let keys = [
            c.audit,
            c.observe_unique,
            c.drain_quarantine,
            c.retained,
            c.released,
            c.unique_checks,
            c.no_op_counts,
            c.skipped_tests,
        ];
        (keys, report)
    });
    checked.put(o);
}

fn entry(entry: &Entry, o: &mut Out) {
    let of = |root: &Option<(DefId, Hash128)>| root.map(|(_, key)| key);
    match entry {
        Entry::Fixture { roots } => {
            o.w.u8(0);
            roots.put(o);
        }
        Entry::Main {
            main: _,
            key,
            inits,
            report,
            worker,
            step,
        } => {
            o.w.u8(1);
            key.put(o);
            inits.put(o);
            report.put(o);
            of(worker).put(o);
            of(step).put(o);
        }
        Entry::Scenario {
            main: _,
            key,
            inits,
            report,
            cleanup,
            hold: _,
        } => {
            o.w.u8(2);
            key.put(o);
            inits.put(o);
            report.put(o);
            cleanup.put(o);
        }
        Entry::Script {
            init: _,
            key,
            before,
            after,
            report,
        } => {
            o.w.u8(3);
            key.put(o);
            before.put(o);
            after.put(o);
            report.put(o);
        }
        Entry::Tests {
            cases,
            step,
            case_items: _,
            units,
            graph,
            unit_offsets,
            runtime_inits,
        } => {
            o.w.u8(4);
            o.w.len_of(cases);
            for (_, key, report) in cases {
                key.put(o);
                report.put(o);
            }
            of(step).put(o);
            units.put(o);
            graph.put(o);
            unit_offsets.put(o);
            runtime_inits.put(o);
        }
        Entry::Inputs(inputs) => {
            o.w.u8(5);
            o.w.len_of(inputs);
            for i in inputs {
                i.number.put(o);
                i.key.put(o);
                i.before.put(o);
                i.after.put(o);
            }
        }
    }
}
