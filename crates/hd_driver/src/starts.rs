//! What a program starts from (#3384): its modules with what each uses and
//! which initialize something, and the functions its host runs.
//! The collection job reads it (`selfhost/src/mono/starts.hd`), decides
//! whether a program is its `main` or a script, orders the
//! initializers, finds the other roots and works out what the host runs.
//!
//! Cost: linear in the modules, their uses and the cases.

use crate::tir::NONE;
use hd_base::{DefId, SliceSort as _};

use super::collect_stage::Rows;
use super::{ChunkPrice, Goal, ProgramTables, Run};

pub(super) struct Starts {
    /// Each function that the host runs, with its module, `None` for one that
    /// the build does not have, or a fixture's definitions.
    pub(super) cases: Vec<(DefId, Option<usize>)>,
    /// What splitting the tests costs, where they may be.
    pub(super) price: Option<ChunkPrice>,
}

impl Run<'_> {
    /// The body that runs module `path`'s top-level statements.
    pub(super) fn init_def(&self, path: &str) -> DefId {
        let names = &self.paths;
        crate::check::init::default_body_def(names, names.item(path, "init"), "init")
    }

    /// Whether later inputs of a session extend what this run links.
    pub(super) fn open_world(&self) -> bool {
        self.session.is_some() || matches!(self.goal, Goal::ReplInput { .. })
    }

    /// The initializer of module `m`; `None` where it has no statement, or an
    /// earlier module of the session ran it. A module read on first use says
    /// whether it has one, so its bodies stay unread.
    fn initializes(&self, p: &ProgramTables, m: usize) -> Option<DefId> {
        let def = self.init_def(&self.table.modules[m].path);
        let has = match self.check[m].get() {
            Some(Some(checked)) => checked.initializes(),
            _ => self.lazy_body(p, def).is_some(),
        };
        (has && !self.is_kept(m)).then_some(def)
    }

    /// The inputs that a REPL build joins, each one's number and module, or
    /// a fixture's own modules.
    fn input_modules(&self) -> Vec<(u32, usize)> {
        let repl = &self.repl_inputs;
        if repl.joined {
            let built = repl.sorted.iter().filter(|(n, ..)| repl.builds(*n));
            return built.map(|(n, m, _)| (*n, *m)).collect();
        }
        (self.fixture_modules().iter())
            .filter_map(|path| Some((0, self.table.module(path)?.idx())))
            .collect()
    }

    /// What this run builds (`pkg.mono.starts.Goal`).
    fn runs(&self) -> u8 {
        match self.goal {
            Goal::Fixture { .. } => 0,
            Goal::Program { .. } => 1,
            Goal::ReplInput { .. } if !self.repl_inputs.joined => 2,
            Goal::Scenario { .. } => 3,
            Goal::ReplInput { .. } => 5,
            _ => 4,
        }
    }

    /// Writes `starts` (`pkg.mono.starts.read_plan`).
    pub(super) fn write_starts(&self, p: &ProgramTables, starts: &Starts, rows: &mut Rows<'_>) {
        let modules = &self.table.modules;
        // A module's number is its path's place, the order of its identity.
        let mut order: Vec<usize> = (0..modules.len()).collect();
        order.sort_stable_by(|&a, &b| modules[a].path.cmp(&modules[b].path));
        let mut at = vec![NONE; modules.len()];
        for (k, &m) in (0..).zip(&order) {
            at[m] = k;
        }
        let numbered =
            |of: &[hd_base::ModuleId]| of.iter().map(|m| at[m.idx()]).collect::<Vec<_>>();
        let tests_goal = matches!(self.goal, Goal::Tests { .. });

        rows.words.u8(self.runs());
        // `module.entry.private-main`: only a `pub` main is the entry point.
        let main = !matches!(self.goal, Goal::Program { .. } | Goal::Scenario { .. });
        let public = |m: usize| self.skim_of(m).public_main;
        let entry = starts.cases.first().and_then(|&(_, m)| m);
        rows.words.u8(u8::from(main || entry.is_some_and(public)));
        rows.count(order.len());
        for &m in &order {
            rows.def(DefId::from_raw(self.module_node(m).raw()));
            rows.def(self.initializes(p, m).unwrap_or(DefId::NONE));
            rows.column(&numbered(&self.deps[m]));
            if tests_goal && modules[m].package == 0 {
                rows.column(&numbered(&self.test_uses[m]));
            } else {
                rows.column(&[]);
            }
        }
        let runs: Vec<_> = (self.init_runs.iter().filter_map(|unit| unit.get()))
            .flatten()
            .collect();
        rows.count(runs.len());
        for cycle in runs {
            rows.count(cycle.len());
            for (run, def) in cycle.iter().zip(self.run_defs(cycle)) {
                let module = self.table.module(&run.module);
                rows.words.u32(module.map_or(NONE, |m| at[m.idx()]));
                rows.def(def);
            }
        }
        rows.count(starts.cases.len());
        for &(def, module) in &starts.cases {
            rows.words.u32(module.map_or(NONE, |m| at[m]));
            rows.def(def);
        }
        let inputs = self.input_modules();
        rows.count(inputs.len());
        for (number, module) in inputs {
            rows.words.u32(number);
            rows.words.u32(at[module]);
        }
        let done = self.session.and_then(|s| s.linked.as_ref());
        let done: Vec<_> = done
            .into_iter()
            .flat_map(crate::wasm::Session::ran)
            .collect();
        rows.count(done.len());
        for key in done {
            rows.words.hash(key);
        }
        // A REPL input reports no result.
        let status = !matches!(self.goal, Goal::ReplInput { .. } | Goal::Fixture { .. });
        rows.words.u8(u8::from(status));
        rows.words.u8(u8::from(self.open_world()));
        rows.words.u8(u8::from(self.session.is_some()));
        rows.words.u8(u8::from(starts.price.is_some()));
        if let Some(price) = starts.price {
            rows.words.u64(price.page);
            rows.words.u64(price.relink);
        }
        let held = self.scenario_hold(p);
        rows.words.u8(u8::from(held.is_some()));
        if let Some((item, active)) = held {
            rows.def(item);
            rows.words.u8(u8::from(active));
        }
    }
}
