//! What a program starts from (#3384): its modules with what each uses and
//! which initialize something, and the functions its host runs.
//! The collection job reads it (`selfhost/src/mono/starts.hd`), orders the
//! initializers, finds the other roots and works out what the host runs.
//!
//! Cost: linear in the modules, their uses and the cases.

use hd_base::{DefId, HashSet, SliceSort as _};
use hd_tir::NONE;

use super::collect_stage::Rows;
use super::{ChunkPrice, Goal, ProgramTables, Run};

/// What a build runs (`pkg.mono.starts.Goal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum What {
    #[cfg(feature = "fixtures")]
    Fixture = 0,
    Main = 1,
    Script = 2,
    Scenario = 3,
    Tests = 4,
    Inputs = 5,
}

pub(super) struct Starts {
    pub(super) what: What,
    /// Each function that the host runs, with its module, or a fixture's
    /// definitions.
    pub(super) cases: Vec<(DefId, usize)>,
    /// What splitting the tests costs, where they may be.
    pub(super) price: Option<ChunkPrice>,
}

impl Starts {
    /// The items that only the host calls. An initializer is none: the program
    /// runs it too.
    pub(super) fn roots(&self) -> HashSet<DefId> {
        match self.what {
            What::Main | What::Scenario | What::Tests => {
                self.cases.iter().map(|&(def, _)| def).collect()
            }
            _ => HashSet::default(),
        }
    }
}

impl Run<'_> {
    /// The body that runs module `path`'s top-level statements.
    pub(super) fn init_def(&self, path: &str) -> DefId {
        let names = self.names();
        crate::check::init::default_body_def(&names, names.item(path, "init"), "init")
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
            let built = repl.sorted.iter().filter(|(n, _)| repl.builds(*n));
            return built.copied().collect();
        }
        (self.fixture_modules().iter())
            .filter_map(|path| Some((0, self.table.module(path)?.idx())))
            .collect()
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
        let numbered = |of: &[usize]| of.iter().map(|&m| at[m]).collect::<Vec<u32>>();

        rows.words.u8(starts.what as u8);
        rows.count(order.len());
        for &m in &order {
            rows.def(DefId::from_raw(self.module_node(m).raw()));
            rows.def(self.initializes(p, m).unwrap_or(DefId::NONE));
            rows.column(&numbered(&self.use_edges(m)));
            rows.column(&numbered(&self.tests_use(m)));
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
            rows.words.u32(at[module]);
            rows.def(def);
        }
        let inputs = self.input_modules();
        rows.count(inputs.len());
        for (number, module) in inputs {
            rows.words.u32(number);
            rows.words.u32(at[module]);
        }
        let done = self.session.and_then(|s| s.linked.as_ref());
        let done: Vec<_> = done.into_iter().flat_map(hd_wasm::Session::ran).collect();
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
    }
}
