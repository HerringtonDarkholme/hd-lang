//! The ownership passes' place in the driver (`docs/compiler/tir-v2.md`,
//! "Where and when the passes run", "What the passes read"): every body
//! the program reaches goes through `pkg.own.run` once, after decoding
//! (`Run::body_of`) or after collection generates it (a supplied or a
//! `dbg` body); a std body in a dev build is owned once per toolchain
//! and settings and stored, and a package body once per body, program
//! declarations and bodies read, and a generic instance once per instance
//! key, generic body, program declarations and bodies read (the keys are
//! `pkg.program.stored`'s). Checked and debug
//! builds, and any build that asks
//! (`Packages::verify_own`), verify the result
//! (`pkg.tir.owned.verify`). [`Env`] answers the passes' own
//! questions from signatures and layouts, and remembers each answer for
//! the run. Three steps read other bodies, so a body's owned form depends
//! on its callees' bodies too: the folds and the inliner that run before
//! the passes ([`Env::fold_and_inline`]) copy callees' checked bodies,
//! argument promotion ([`Env::promoted_copy`]) reads a callee's owned
//! body, and a default body's result type is its checked body's root.

use std::cell::RefCell;

use hd_base::HashMap;
use hd_base::{DefId, Hash128, NotImplemented, StableHasher, Stage, StageResult};
use hd_opt::steps::Step;
use hd_tir::Body;
use hd_types::{Ty, TyData, TyList};

use self::reads::Reads;
use super::own_answers::{Decided, Member};
use super::{Env, LazyBody, ProgramTables, Run, lock};

pub(super) mod entries;
pub(super) mod names;
pub(crate) mod reads;
pub(crate) mod recorded;
mod rounds;
pub(super) mod scans;
pub(super) mod walk;

thread_local! {
    /// What a checked count report names the program being built by: a
    /// test harness sets it before each build ([`copy_report_label`]).
    static COPY_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Names the builds this thread runs next in a checked count report: a
/// conformance case's path.
pub fn copy_report_label(label: &str) {
    COPY_LABEL.with(|l| label.clone_into(&mut l.borrow_mut()));
}

/// The harness's source label also resolves a virtual `main.hd` in a
/// checked count report; it never participates in ownership decisions.
#[cfg(feature = "checked-report")]
pub(super) fn count_report_label() -> String {
    COPY_LABEL.with(|l| l.borrow().clone())
}

/// The run's release summaries (`crates/hd_opt/DESIGN.md` §9,
/// "What a summary says"): per instance the passes ran over, what its code
/// says of its parameters. Only looked up, never iterated, so output
/// stays deterministic. Type checking never reads it.
#[derive(Default)]
pub(super) struct Summaries {
    /// The entries the passes read of other components, each read
    /// recorded as it is answered ([`recorded::Recorded`]).
    recorded: recorded::Recorded,
    /// The named instances, by their names ([`Env::name`]): a
    /// stored component's recorded read names its callee so (`reads`).
    nodes: std::sync::Mutex<HashMap<Hash128, Node>>,
    /// Per instance, what a call of it does as the inliner reads it, which
    /// one stage found and the others take (`pkg.program.effects`): never
    /// partial, unlike `recorded`'s memory. Those of a component come and are
    /// read together, so that a stage never has some of its members alone.
    effects: std::sync::Mutex<HashMap<Node, EffectWords>>,
}

/// A summary of what an instance's calls do, as the stage wrote it
/// (`pkg.program.effects`).
pub(super) type EffectWords = [u32; 15];

impl Summaries {
    /// Those of `nodes`, all as they are at one moment.
    pub(super) fn effects_of(&self, nodes: &[Node]) -> Vec<Option<EffectWords>> {
        let effects = lock(&self.effects);
        nodes.iter().map(|n| effects.get(n).copied()).collect()
    }

    /// Keeps what one search found, at one moment.
    pub(super) fn effects_found(&self, found: Vec<(Node, EffectWords)>) {
        let mut effects = lock(&self.effects);
        for (node, words) in found {
            // The first is kept: a second says the same.
            effects.entry(node).or_insert(words);
        }
    }
}

/// The marker that an instance has for each row parameter (`pkg.mono`): the
/// row's keys come in the context.
const OPEN_ROW: u32 = hd_types::CANON_MARKERS + 1;

/// An instance the summaries describe: an item and its type arguments as
/// collection keys them ([`Env::node`]). A non-generic item's, and
/// a generic item's own body's, has none.
pub(super) type Node = (DefId, TyList);

/// What inlining makes of an instance: its body, with a hash that covers all
/// it read, and what the walk reads of it.
pub(super) struct Expanded {
    pub(super) body: Body,
    pub(super) hash: Hash128,
    pub(super) facts: walk::Facts,
    /// What inlining it read.
    pub(super) reads: Reads,
}

/// An exclusive copy: the parameters it relies on, and the body after the
/// passes ([`recorded::Recorded::exclusive`]).
pub(super) type Exclusive = (u64, std::sync::Arc<Body>);

/// The `own` view's line for `body`'s summary in `all`, as the stage wrote it
/// (`pkg.program.job`): empty for a body the passes did not own.
pub(super) fn summary_line(body: &Body, all: &Summaries) -> String {
    let (summary, _) = all.recorded.after_collection((body.item, TyList::EMPTY));
    String::from_utf8_lossy(&summary.view).into_owned()
}

impl Env<'_> {
    /// The run's tables, which name the ids of a stage's request.
    pub(super) fn tables(&self) -> hd_tir::body::Names<'_> {
        self.run.tables()
    }
}

impl Env<'_> {
    /// Whether `item` is a root of the entry that only the entry calls:
    /// `main`, or a test case. Such a root with no suspension point runs
    /// as a plain function, on its first poll.
    pub(super) fn entry_root(&self, item: DefId) -> bool {
        self.run
            .entry_roots
            .get()
            .is_some_and(|roots| roots.contains(&item))
    }
}

impl Env<'_> {
    /// Instance `(def, args)` as collection keys it ([`Node`]): a
    /// row-polymorphic body is compiled once, whatever keys its row argument
    /// lists, and takes those keys' providers in a context
    /// (`req.poly.one-body`, `crates/hd_mono/DESIGN.md` §12.4).
    pub(super) fn node(&self, def: DefId, args: TyList) -> Node {
        let pool = &self.run.pool;
        let owner = self.generics_owner(def);
        let rows = self.generic_rows(owner);
        if !rows.contains(&true) {
            return (def, args);
        }
        // A trait's own arguments stay as they are: they choose its
        // implementation.
        let fixed = (self.parent(owner)).filter(|&(parent, _)| self.impl_head(parent).is_none());
        let fixed = fixed.map_or(0, |(_, n)| n);
        let open = pool.intern_ty(&TyData::Canon(OPEN_ROW));
        let mut all = pool.list_items(args).to_vec();
        for (arg, _) in (all.iter_mut().zip(rows).skip(fixed)).filter(|&(_, row)| row) {
            *arg = open;
        }
        (def, pool.list(&all))
    }

    /// A lifted generic local function's own body shows as `path#k` in
    /// the own and WAT views.
    fn render_lifted(&self, (def, args): Node, owned: &Body) {
        if self.run.host.render_tir.is_empty() {
            return;
        }
        let lifted = lock(&self.run.lifted).get(&(def, args)).cloned();
        for k in lifted.unwrap_or_default() {
            let k = u16::try_from(k).unwrap_or(u16::MAX);
            self.run.render_own(self.p, def, k, owned);
        }
    }

    /// Instance `node`'s body before the passes: an item's own body, or a
    /// generic item's at its type arguments (`pkg.mono.instance.instantiate`: its
    /// types substituted, its bound calls chosen as impl or builtin
    /// calls); then folded and inlined
    /// ([`Env::fold_and_inline`]). A non-generic item's own body is its
    /// one instance's. Dev and release run these stages in one order.
    ///
    /// # Errors
    /// [`Env::fold_and_inline`]'s.
    pub(super) fn inlined_instance(&self, node: Node) -> StageResult<Option<Expanded>> {
        let _span = super::phase("collect: inline");
        if self.collection_writes(node.0) {
            return Ok(None);
        }
        let made = self.fold_and_inline(node)?;
        if made.is_some() && node.1 != TyList::EMPTY {
            lock(&self.run.counters).instances_built += 1;
        }
        Ok(made)
    }

    /// Whether `def` is an intrinsic other than a `std.simd` one, whose
    /// instances have no body here: its source body is a placeholder, and
    /// collection writes and owns any body one runs (a `dbg` body,
    /// `Env::dbg_body`). So none is stored or looked up.
    pub(super) fn collection_writes(&self, def: DefId) -> bool {
        self.intrinsic(def).is_some_and(|k| !k.starts_with("simd_"))
    }

    /// Generic instance `node`'s body after the passes
    /// (`Env::instance_body`), as a bottom-up walk ([`Run::owned_bottom_up`])
    /// owned it, or took it from the store; `None` when it has no body.
    pub(super) fn owned_instance(&self, node: Node) -> StageResult<Option<std::sync::Arc<Body>>> {
        let known = || lock(&self.run.instances).get(&node).cloned();
        let owned = known().or_else(|| {
            // No walk owned it, as one ends at the depth limit: its callees are
            // past the limit too, and are asked for alone. It is not kept, as
            // each entry would hold its types whole, a level deeper than the
            // last one's.
            self.make_alone(node, None);
            known()
        });
        let owned = owned.transpose()?.flatten();
        if let Some(owned) = &owned {
            self.render_lifted(node, owned);
        }
        Ok(owned)
    }

    /// What a call of instance `node` writes, where a walk recorded that: a
    /// byte, whether one did, first (`pkg.program.memory.read_known`).
    pub(super) fn write_memory(
        &self,
        node: Node,
        w: &mut hd_base::wire::Writer,
        reads: &mut Reads,
    ) {
        let known =
            (self.run.summaries.as_ref()).and_then(|a| a.recorded.memory(self, node, reads));
        if let Some(known) = super::opt_answers::opt(known, w) {
            w.blob(&known);
        }
    }

    /// Release (#1118): the exclusive copy of `def`'s instance at `args`,
    /// which borrows through the parameters in its mask across calls that
    /// may write, and which a call may run where
    /// `pkg.mono.exclusive.exclusive_call` holds.
    pub(super) fn exclusive_body(&self, def: DefId, args: TyList) -> Option<Exclusive> {
        let all = self.run.summaries.as_ref()?;
        all.recorded.exclusive(self.node(def, args))
    }

    /// The fields of each reference parameter's referent that instance `node`
    /// may touch, as its summary has them.
    pub(super) fn param_fields(&self, node: Node, reads: &mut Reads) -> recorded::Section {
        (self.run.summaries.as_ref()).map_or_default(|all| all.recorded.fields(self, node, reads))
    }

    /// What the ownership passes make of `members`, whose inlined bodies are
    /// `bodies`, each with the hash of its owned form; or why they refused it.
    /// `recursive` when they call each other or one calls itself; `counted`
    /// unless a stored component is made again to be compared, which is no
    /// work the build needed. `reads` takes in what the passes read.
    fn own_members(
        &self,
        members: &[Node],
        recursive: bool,
        mut bodies: Inlined,
        counted: bool,
        reads: &mut Reads,
    ) -> StageResult<Vec<StageResult<(Decided, Hash128)>>> {
        let _span = super::phase("collect: own passes");
        let run = self.run;
        let mut hashes = Vec::with_capacity(members.len());
        let mut given = Vec::with_capacity(members.len());
        for &n in members {
            let (form, hash) = bodies.remove(&n).ok_or_else(no_body)?;
            let body = self.inlined_body(n, form, counted).ok_or_else(no_body)?;
            if counted {
                run.count_owned(n);
            }
            #[cfg(feature = "testing")]
            test_hooks::observe_call_effects(self, &body)?;
            let writes = (run.summaries.as_ref())
                .and_then(|all| all.recorded.memory(self, n, reads))
                .is_none_or(|w| !w.is_empty());
            hashes.push(after_passes(hash));
            given.push(Member {
                silent: run.summarizes() && !writes,
                body,
                args: n.1,
            });
        }
        let made = self.own_in_stage(&given, recursive, reads)?;
        let owned = made.iter().filter_map(|d| d.as_ref().ok());
        let copied = owned.clone().filter(|d| d.exclusive.is_some()).count();
        let mut counters = lock(&run.counters);
        if counted {
            counters.uncached_owned += copied;
        }
        if run.gates.runs(Step::VerifyElaborated) {
            counters.elaborated_verified += copied + owned.count();
        }
        drop(counters);
        let made = made.into_iter().zip(hashes);
        Ok(made.map(|(d, hash)| Ok((d?, hash))).collect())
    }

    /// Whether what the summary of instance `node` says is final: it has none,
    /// as a declaration with no body never does, or its component is owned.
    pub(super) fn settled(&self, node: Node) -> bool {
        if !self.has_body(node.0) {
            return true;
        }
        if node.1 == TyList::EMPTY {
            // How far the walk came is no input of the body that asks.
            (self.run.lazy_body(self.p, node.0)).is_some_and(|b| b.owned.get().is_some())
        } else {
            lock(&self.run.instances).contains_key(&node)
        }
    }

    /// Release (`crates/hd_opt/DESIGN.md` §9, "Who reads them"): the
    /// parameters of settled instance `node` that every caller passes with no
    /// count, as its summary lends them, and the reference parameters that
    /// its exclusive copy relies on, a bit each.
    pub(super) fn summary_masks(&self, node: Node, reads: &mut Reads) -> (u64, u64) {
        let Some(all) = &self.run.summaries else {
            return (0, 0);
        };
        (
            all.recorded.lent(self, node, reads),
            all.recorded.relies(self, node, reads),
        )
    }

    /// The parameters that settled instance `node` receives with no count, as
    /// its summary lends them, beside what its declaration does
    /// (`pkg.program.job.Stage.decide_lending`): what every caller's passes
    /// read of it, for collection, whose result no store keeps.
    pub(super) fn lent(&self, node: Node) -> u64 {
        (self.run.summaries.as_ref()).map_or(0, |all| all.recorded.after_collection(node).0.lends)
    }
}

/// The hash of the owned form of an inlined body with hash `inlined`.
fn after_passes(inlined: Hash128) -> Hash128 {
    let mut k = StableHasher::new("own-passes");
    k.hash(inlined);
    k.finish()
}

fn no_body() -> NotImplemented {
    // ruled out: a job gives a result for each body.
    NotImplemented::bug(Stage::Collect, "the passes gave no body")
}

/// Each inlined body of a release walk and its hash
/// ([`Run::owned_bottom_up`]).
type Inlined = HashMap<Node, (walk::Form, Hash128)>;

/// What a component's owning gave of one member.
struct Owned {
    node: Node,
    /// Its owned form and that one's hash, or why the passes refused it.
    made: StageResult<(Body, Hash128)>,
    /// Of its stored bytes, where a dev link reads them ([`Wire`]).
    named: Option<Named>,
}

impl Run<'_> {
    /// The body table's entry for `def`. An answer to a stage reads it through
    /// [`Env::checked_body`], which states that.
    pub(super) fn lazy_body<'p>(&self, p: &'p ProgramTables, def: DefId) -> Option<&'p LazyBody> {
        p.body_entry(self.paths.hash(hd_base::PathId::from_raw(def.raw())), def)
    }

    /// Runs `f` with the passes' view of the program.
    pub(super) fn with_env<T>(&self, p: &ProgramTables, f: impl FnOnce(&Env<'_>) -> T) -> T {
        f(&Env { run: self, p })
    }

    /// What every package body's, instance's and unit's key holds
    /// besides the unit itself: the toolchain and the
    /// passes, and the root package's key and settings. The program's
    /// declarations are not in it: a stored unit's key holds those its
    /// emission names (`unit_decls`), and a stored owned form records
    /// those its passes could read ([`Run::reads_with_decls`]), so adding a
    /// function no body names keeps every entry (#3342).
    pub(super) fn hash_run_settings(&self, k: &mut StableHasher) {
        k.hash(self.toolchain);
        k.hash(self.gates.key());
        k.hash(self.package_key);
        k.hash(self.root_settings);
    }

    /// What `t` is across builds ([`hd_types::content`]).
    pub(super) fn type_content(&self, t: Ty) -> Option<Hash128> {
        lock(&self.type_contents).hash((&self.pool, &self.paths, &self.syms), t)
    }

    /// The stable hashes of the paths inlined body `form` names: its
    /// stored bytes' tables, or those its encoding writes. `None` when it
    /// has no wire form.
    fn inlined_paths(&self, form: &walk::Form) -> Option<Vec<Hash128>> {
        match form {
            walk::Form::Stored(wire) => hd_tir::body::path_hashes(wire),
            walk::Form::Body(body) => {
                (body.paths(self.tables()).ok()).map(|paths| self.path_hashes(&paths))
            }
        }
    }

    /// Each path's stable hash.
    pub(super) fn path_hashes(&self, paths: &[hd_base::PathId]) -> Vec<Hash128> {
        paths.iter().map(|&p| self.paths.hash(p)).collect()
    }

    /// The digest of the declarations checked body `lazy`'s stored tables
    /// name, each by its deep hash ([`unit_decls::Decls::rows`]), once per
    /// run: what a [`DeclRows`] body row records and a later build
    /// compares. `None` when the body has no bytes or a declaration it
    /// names has no wire form. Cost: one hash per path row of its tables
    /// and one probe per path, on its first ask.
    pub(super) fn body_decls(&self, p: &ProgramTables, lazy: &LazyBody) -> Option<Hash128> {
        *lazy.decls.get_or_init(|| {
            let (_, entry, at) = lazy.wire.as_ref()?;
            let paths = hd_tir::body::path_hashes(entry.get(at.clone())?)?;
            let rows = self.decls(p).rows(&self.names(), paths, &[]);
            let mut k = StableHasher::new("body-declarations-v1");
            k.len(rows.len());
            for (path, deep) in rows {
                k.hash(path);
                k.hash(deep);
            }
            Some(k.finish())
        })
    }

    /// Counts that the passes own node `n`.
    fn count_owned(&self, n: Node) {
        let path = self.names().path(n.0);
        let mut counters = lock(&self.counters);
        let owned = if n.1 == TyList::EMPTY {
            &mut counters.bodies_owned
        } else {
            &mut counters.instances_owned
        };
        owned.push(path);
    }

    /// Whether node `n` is owned, or has no body to own.
    fn is_owned(&self, p: &ProgramTables, n: Node) -> bool {
        if n.1 == TyList::EMPTY {
            self.lazy_body(p, n.0)
                .is_none_or(|b| b.owned.get().is_some())
        } else {
            lock(&self.instances).contains_key(&n)
        }
    }

    /// Owns the instances `roots` reach by their calls, in the rounds the
    /// stage asks for (`pkg.program.walk`; `own/rounds.rs` works them).
    /// Release records each body's summary (`crates/hd_opt/DESIGN.md` §9,
    /// "Where they are computed"), which its callers' passes read. Dev
    /// records none, and a body it takes from the store is neither inlined
    /// nor owned nor walked through (#2106).
    ///
    /// Each instance's body is its item's own, or a generic item's at its
    /// type arguments ([`Env::inlined_instance`]), and the passes run over
    /// it once: an item's own body is its lazy body's owned entry, a
    /// generic instance's is kept for collection (`Run::instances`), and so
    /// is why the passes refuse one, for whoever asks for it.
    ///
    /// Collection asks for each body by its own call, and a body taken from
    /// the store ends its walk at once, so the callees of a stored body are
    /// probed when it is taken, for the walks collection starts next.
    /// Cost: one store probe per dev node, or two for one that a walk probed
    /// before another reached it, and one lock per component.
    pub(super) fn owned_bottom_up(&self, p: &ProgramTables, roots: &[Node]) {
        // A walk has nothing to do for a body that is owned, and each walk is
        // a job of its own.
        let roots: Vec<Node> = (roots.iter().copied())
            .filter(|&n| !self.is_owned(p, n))
            .collect();
        if roots.is_empty() {
            return;
        }
        let _span = super::phase("collect: own bottom-up");
        // Every stored form is checked against them, on any thread, and here
        // the jobs that make them can still divide among the threads.
        self.decls(p);
        if let Err(e) = self.with_env(p, |env| env.own_walk(&roots)) {
            lock(&p.bodies.own_error).get_or_insert_with(|| e.to_string());
        }
    }

    /// Keeps what the passes made of a node, or why they refused it: an
    /// instance's for collection, an item's own in its lazy body, with what
    /// its stored bytes say.
    fn keep_owned(&self, p: &ProgramTables, owned: Owned) {
        let Owned { node, made, named } = owned;
        if node.1 != TyList::EMPTY {
            let made = made.map(|(body, _)| std::sync::Arc::new(body));
            if let (Ok(body), Some(named)) = (&made, named) {
                keep_wire(p, body, Some(body), named);
            }
            lock(&self.instances).insert(node, made.map(Some));
        } else if let Some(lazy) = self.lazy_body(p, node.0)
            && lazy.owned.set(made).is_ok()
            && let (Some(Ok((body, _))), Some(named)) = (lazy.owned.get(), named)
        {
            keep_wire(p, body, None, named);
        }
    }

    /// Notes that instance `n` has no body.
    fn keep_bodiless(&self, n: Node) {
        if n.1 != TyList::EMPTY {
            lock(&self.instances).insert(n, Ok(None));
        }
    }

    /// Verifies `body`, taken from the store, in a build that verifies one:
    /// `Collect` fails with what the verifier finds first.
    fn verify_taken(&self, p: &ProgramTables, body: &Body) {
        #[cfg(feature = "testing")]
        let armed = test_hooks::verify_stored(self, p, body);
        #[cfg(not(feature = "testing"))]
        let armed = false;
        // A verifying build holds a stored body to the verifier its cold
        // build passed, so a store or wire fault fails it as a cold one
        // would (#2861).
        let verifies =
            self.verifies_cache_hits() || (self.verifies_own() && !self.is_std_def(body.item));
        if !armed && !verifies {
            return;
        }
        let found = match self.with_env(p, |env| env.verify_elaborated(body)) {
            Ok(found) => found,
            Err(e) => Some(e.what),
        };
        if let Some(found) = found {
            let path = self.names().path(body.item);
            lock(&p.bodies.own_error).get_or_insert(format!("`{path}`: {found}"));
        }
        lock(&self.counters).stored_verified += 1;
    }
}

/// An owned form's wire content hash (`hd_tir::body::tir_hash`) and
/// the declarations its tables name, from the bytes the store holds or
/// was just given: a dev link's unit key reads them ([`Wire`]) instead of
/// encoding the body again.
/// The final field records which types the key supplies for the debug
/// re-encoding check. Reach and unit keys include the instance identity.
pub(super) type Named = (Hash128, Box<[DefId]>, TyList);

/// [`Named`] of an owned form's bytes `wire`, whose tables name `paths`.
/// The 32-byte rows of a stored section, each two hashes: a path and
/// what it had; `None` when the section is not whole rows.
fn hash_rows(section: &[u8]) -> Option<impl Iterator<Item = (Hash128, Hash128)> + '_> {
    let (rows, rest) = section.as_chunks::<32>();
    rest.is_empty().then(|| {
        rows.iter().map(|row| {
            let (a, b) = row.split_at(16);
            let half = |h: &[u8]| Hash128(u128::from_le_bytes(h.try_into().unwrap_or([0; 16])));
            (half(a), half(b))
        })
    })
}

fn named(wire: &[u8], paths: &[hd_base::PathId], args: TyList) -> Named {
    let defs = paths.iter().map(|p| DefId::from_raw(p.raw())).collect();
    (hd_tir::body::tir_hash(wire), defs, args)
}

/// The [`Named`] of a body the run keeps, by its address
/// (`ProgramTables::wires`). An instance's entry holds its body, so no
/// later body takes the address; an item's lives in its lazy body, as
/// long as the tables.
pub(super) struct Wire {
    pub(super) named: Named,
    _keep: Option<std::sync::Arc<Body>>,
}

/// Keeps `named` for `body`, now placed where the run keeps it; `keep` is
/// an instance's shared body.
pub(super) fn keep_wire(
    p: &ProgramTables,
    body: &Body,
    keep: Option<&std::sync::Arc<Body>>,
    named: Named,
) {
    let wire = Wire {
        named,
        _keep: keep.cloned(),
    };
    let at = std::ptr::from_ref(body).addr();
    p.wires.write(at as u64).insert(at, wire);
}

#[cfg(feature = "testing")]
pub(crate) mod test_hooks;

#[cfg(test)]
mod room_bytes_tests {
    /// The range proofs bound a list's length by `ROOM_BYTES` of
    /// `selfhost/src/layout/facts.hd`; std's `room_bytes`, which `room`
    /// compares with, is what enforces it.
    /// A change to either side alone fails here, rather than leave a proof
    /// that removes a check which can fire.
    #[test]
    fn room_bytes_match_std() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/memory.hd");
        let text = std::fs::read_to_string(path).expect("std's memory module");
        let limit = text.find("pub fn room_bytes(").expect("its limit");
        let limits: Vec<u64> = (text[limit..].lines().skip(1).take(1))
            .filter_map(|l| l.trim().strip_prefix("0x"))
            .map(|hex| u64::from_str_radix(hex, 16).expect("a hexadecimal byte limit"))
            .collect();
        let proofs = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../selfhost/src/layout/facts.hd"
        );
        let proofs = std::fs::read_to_string(proofs).expect("the proofs' limit");
        let bound = proofs
            .split_once("pub let ROOM_BYTES: u64 = 0x")
            .and_then(|(_, rest)| rest.lines().next())
            .map(|hex| hex.replace('_', ""));
        let bound = bound.and_then(|hex| u64::from_str_radix(&hex, 16).ok());
        assert_eq!(limits, Vec::from_iter(bound), "std's room limit");
        let start = text.find("pub fn room(").expect("std.rt.memory has `room`");
        // The function's body: its indented lines, up to the next item.
        let tests: Vec<&str> = text[start..]
            .lines()
            .skip(1)
            .take_while(|l| l.is_empty() || l.starts_with(' '))
            .filter_map(|l| l.trim().strip_prefix("if bytes > "))
            .collect();
        assert_eq!(
            tests,
            ["room_bytes():"],
            "`room` must refuse more than room_bytes() bytes, in one test"
        );
    }

    /// The allocator's owner table has an entry for each page a shared heap
    /// may have, so `owner_entry` needs no bound check: std's
    /// `shared_pages` is the back end's declared maximum.
    #[test]
    fn shared_pages_match_the_declared_heap() {
        use hd_base::WasmTarget;
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/alloc.hd");
        let text = std::fs::read_to_string(path).expect("std's allocator");
        let start = text.find("fn shared_pages(").expect("its `shared_pages`");
        let body = text[start..].lines().nth(1).expect("a one-line body");
        let pages: Vec<u64> = body
            .split_whitespace()
            .filter_map(|word| u64::from_str_radix(word.strip_prefix("0x")?, 16).ok())
            .collect();
        assert_eq!(
            pages,
            [WasmTarget::Wasm64, WasmTarget::Wasm32].map(hd_wasm::shared_heap_pages),
            "a shared heap's pages on Wasm64, then on Wasm32: {body}"
        );
    }
}
