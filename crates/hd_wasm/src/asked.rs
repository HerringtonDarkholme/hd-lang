//! What the linker written in hd is asked of the program's entry
//! (`Asked` of `selfhost/src/emit/rt/start.hd`): what its host runs, and the
//! runtime's functions. The linker makes the exports.
//!
//! cost: linear in the entry.

use hd_base::{DefId, Hash128};

use crate::module::Module;
use crate::module::wire::{Out, Wire};
use crate::{Entry, Input, Runtime};

/// Writes the entry's section of `input`'s link.
pub(crate) fn put(input: &Input<'_>, m: &Module, o: &mut Out) {
    // The count shims come with the units: the entry asks for none itself.
    0u32.put(o);
    runtime(&input.runtime, o);
    #[cfg(feature = "checked-report")]
    m.allocation_kind_reporting.put(o);
    #[cfg(not(feature = "checked-report"))]
    false.put(o);
    entry(&input.entry, o);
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
