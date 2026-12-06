//! A release link's per-function optimization ([`Module::optimize`]),
//! in segments split at the whole-program steps between them, which read
//! a summary of each function, as LLVM `ThinLTO`'s thin link reads each
//! module's summary rather than its code:
//! - `Locals`, the local folds and rules; then `static_values` reads each
//!   function's [`crate::opt::Values`];
//! - `Counts`, the static counts under the function's proved parameters;
//!   then `quiet_functions` reads each function's [`crate::opt::Quiet`];
//! - `Quiet`, the calls of quiet functions go and the known counts inline;
//!   then, when any inlined, the link reaches again over the bodies' edges;
//! - `Tests`, the count tests; then the link reaches again;
//! - `Rules`, the block, constant, loop and drop rules, then the lookup
//!   tables, one function after another in symbol order.
//!
//! A segment reads only its function, the arities, the symbols, the
//! vtables and the answers of the steps before it, so the functions run
//! it on the task's threads (#2383). Where hd differs from `ThinLTO`: a
//! whole-program step reads the summary of the segments before it, not of
//! the input, as each step's answer changes the code the next one reads.

use super::{Func, Module, Sym, SymId};
use crate::opt::Arity;
use crate::static_data::DataRank;

/// The segments of a function's optimization, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seg {
    Locals,
    Counts,
    Quiet,
    Tests,
    Rules,
}

/// The pipeline's settings and the whole-program answers known so far.
pub(super) struct Pipeline<'a> {
    pub(super) arity: &'a Arity,
    pub(super) counts: crate::count_tests::Counts,
    /// Whether the known counts inline (`opt::inline_counts`).
    pub(super) inline: bool,
    pub(super) params: Vec<Vec<bool>>,
    pub(super) free: Vec<Option<usize>>,
    pub(super) any_inlined: bool,
}

impl Pipeline<'_> {
    /// Runs segment `seg` of function `id`; gives whether it inlined
    /// counts (`Quiet`).
    fn run(&self, seg: Seg, id: SymId, f: &mut Func, vtables: &[super::VTable]) -> bool {
        let arity = self.arity;
        match seg {
            Seg::Locals => {
                crate::opt::fold_local_constants(f, &|_, _| None);
                crate::opt::locals(f, arity);
            }
            Seg::Counts => {
                let params = self.params.get(id.idx()).map_or(&[][..], Vec::as_slice);
                if crate::opt::static_counts(f, self.counts.retain, arity, params) {
                    crate::opt::locals(f, arity);
                }
            }
            Seg::Quiet => {
                let free = |s: SymId| self.free.get(s.idx()).copied().flatten();
                if crate::opt::drop_quiet_calls(f, &free) {
                    crate::opt::locals(f, arity);
                }
                if self.inline && crate::opt::inline_counts(f, self.counts.acyclic) {
                    crate::opt::locals(f, arity);
                    return true;
                }
            }
            Seg::Tests => {
                if self.any_inlined {
                    f.rebuild_callees();
                }
                // Glue, a helper, a count shim or a cell's release glue,
                // keeps its counts plain calls: the runtime's count
                // functions test null and static data, and a collection's
                // trace hands each release to `visit` there. A lowering
                // interns at most one new symbol (the checked build's
                // `skipped`) and one new global (`Global::Tracing`), so
                // each table's ids end the same at any thread count.
                let glue = matches!(
                    &*f.symbol(id),
                    Sym::Helper(_) | Sym::Shim(..) | Sym::CellDrop(_)
                );
                if !glue && crate::count_tests::lower(f, self.counts) {
                    crate::opt::locals(f, arity);
                    f.rebuild_callees();
                }
            }
            Seg::Rules => {
                let words = |k: usize, offset: u64| super::static_word(vtables.get(k)?, offset);
                // Branches and labels that only fall through split the
                // straight-line runs the local rules read.
                if crate::opt::blocks(f, arity) {
                    crate::opt::locals(f, arity);
                }
                if crate::opt::fold_local_constants(f, &words) {
                    crate::opt::locals(f, arity);
                    crate::opt::blocks(f, arity);
                    f.rebuild_callees();
                }
                if crate::opt::delete_empty_loops(f) {
                    crate::opt::locals(f, arity);
                    crate::opt::blocks(f, arity);
                }
                crate::opt::coalesce(f);
                if crate::opt::version_loop_bounds(f) {
                    crate::opt::locals(f, arity);
                    crate::opt::coalesce(f);
                }
                if crate::opt::drops(f) {
                    crate::opt::locals(f, arity);
                }
            }
        }
        false
    }
}

fn sym_id(k: usize) -> SymId {
    // ruled out: every function was registered under a u32 SymId.
    SymId(u32::try_from(k).unwrap_or(u32::MAX))
}

/// Runs segment `seg` of each function, on the task's threads; gives
/// whether any function inlined counts (`Quiet`).
pub(super) fn run(m: &mut Module, p: &Pipeline<'_>, seg: Seg) -> bool {
    let vtables = &m.vtables;
    let inlined = std::sync::atomic::AtomicBool::new(false);
    hd_sched::par_each_mut(&mut m.funcs, |k, f| {
        if let Some(f) = f
            && p.run(seg, sym_id(k), f, vtables)
        {
            inlined.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    inlined.into_inner()
}

/// Each function's [`crate::opt::Quiet`], for `quiet_functions`.
pub(super) fn quiet(m: &Module) -> Vec<Option<crate::opt::Quiet>> {
    (m.funcs.iter().enumerate())
        .map(|(k, f)| Some(crate::opt::quiet(&m.symbols.get(sym_id(k)), f.as_ref()?)))
        .collect()
}

/// The lookup tables, one function after another in symbol order, each
/// requesting its records at its function's rank.
pub(super) fn tables(m: &mut Module, arity: &Arity) {
    for id in 0..m.funcs.len() {
        let Some(mut f) = m.funcs[id].take() else {
            continue;
        };
        m.data_rank = f.data_rank;
        let lowered = crate::tables::lower(&mut f, |bytes, align, pointers| {
            m.static_record(bytes, align, pointers)
        });
        m.data_rank = DataRank::Toolchain;
        if lowered {
            crate::opt::locals(&mut f, arity);
            crate::opt::coalesce(&mut f);
        }
        m.funcs[id] = Some(f);
    }
}
