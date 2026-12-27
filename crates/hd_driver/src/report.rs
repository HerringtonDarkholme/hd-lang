//! The counters of a run.

use hd_base::SliceSort as _;
use std::collections::BTreeMap;

use hd_base::Hash128;

/// What the inliner did, as its jobs tell it (`selfhost/src/inline/driver.hd`,
/// `Work`).
#[derive(Clone, Copy, Debug, Default)]
pub struct InlineWork {
    /// The copies asked for that no earlier one answered.
    pub preparations: usize,
    /// The copies that another instance of the stage had made.
    pub taken: usize,
    /// Of those, the ones given their instance's cleanup.
    pub simplified: usize,
    /// The rows judged as call sites.
    pub rows: usize,
    /// The most copies in progress at once, one inside another.
    pub depth: usize,
}

/// What one run did: tasks, cache hits and misses per entry kind, and the
/// units it recomputed. Stage times come from the caller's clock.
#[derive(Default, Debug, Clone)]
pub struct Counters {
    pub tasks: BTreeMap<&'static str, usize>,
    pub hits: BTreeMap<&'static str, usize>,
    pub misses: BTreeMap<&'static str, usize>,
    pub modules_checked: Vec<String>,
    pub ifaces_built: Vec<String>,
    pub parsed: Vec<String>,
    /// Modules whose TIR was decoded from their `check` entry, each once.
    pub tir_decoded: Vec<String>,
    /// How many TIR bodies were decoded: only the ones collection and
    /// emission reach (#49).
    pub bodies_decoded: usize,
    /// The item bodies the ownership passes ran on, by path, sorted,
    /// rather than reading their owned form from the store (#2028).
    pub bodies_owned: Vec<String>,
    /// The generic instances the ownership passes ran on, by item path,
    /// sorted, rather than reading their owned form from the store (#2106).
    pub instances_owned: Vec<String>,
    /// The bodies a release walk inlined, by item path, sorted, rather
    /// than reading their inlined form from the store (#2826).
    pub bodies_inlined: Vec<String>,
    /// The instances whose units a dev link emitted, by item path,
    /// sorted, rather than taking them from the store (#2423).
    pub units_emitted: Vec<String>,
    /// How many units a dev link took from the store (#2423).
    pub units_reused: usize,
    /// How many functions of the units a release link's passes ran on, rather
    /// than taking what an earlier link of the program made of them
    /// (`pkg.wasm_opt.kept`).
    pub linked_functions: usize,
    /// How many bodies went to the stage for collection to read (#3384): in
    /// a dev build, only those whose scans the job that owned them could not
    /// keep, and those the compiler writes.
    pub collected_bodies: usize,
    /// How many nodes the ownership walks probed the store for an owned
    /// form (#2106): none in release, which keys each component's owned
    /// form instead (#2826).
    pub owned_probes: usize,
    /// Of those, the probes a walk made one at a time (#2637).
    pub owned_serial_probes: usize,
    /// Dev bodies prepared in a batch of independent instances (#3351).
    /// Counts work eligible for parallel execution even on one thread.
    pub batched_inlines: usize,
    /// How many bodies' elaborated form the build verified
    /// (`pkg.tir.owned.verify`): one per body the ownership
    /// passes ran on, in a build that verifies them; none in any other.
    pub elaborated_verified: usize,
    /// Ownership-pass runs with no Owned cache entry: in a release build,
    /// the bodies the compiler writes and exclusive copies; in any, those
    /// collection owns in its own job. A verifying build verifies these too.
    pub uncached_owned: usize,
    /// How many owned bodies taken from the store were verified: each, in
    /// a build that verifies the ownership passes or one a test armed to
    /// (`testing::verify_stored_bodies`).
    pub stored_verified: usize,
    /// The bodies a release walk decoded from their stored inlined form
    /// because their component's passes ran, by item path, sorted
    /// (#2826): the walk reads a stored body's callees and memory
    /// equation from the store beside it.
    pub inlined_decoded: Vec<String>,
    /// The owned bodies decoded from their stored bytes, by item path, sorted:
    /// those that collection or the link read the code of.
    pub owned_decoded: Vec<String>,
    /// The type rows a dev link's declaration graph wrote to fingerprint
    /// the program's declarations, each distinct type once (#2423).
    pub decl_rows: usize,
    /// The work of the inliner's callee preparation.
    pub inline_work: InlineWork,
    /// Generic instance bodies built (`pkg.mono.instance.instantiate`): one per
    /// distinct item and type arguments the run owns.
    pub instances_built: usize,
    /// How many unit interface item records were decoded from blobs:
    /// only the ones the run reads (#213).
    pub iface_records: usize,
    /// Of those, the records of items other than impls and traits, which
    /// the solver's tables and the method index read whole: the ones the
    /// run named.
    pub iface_other_records: usize,
    pub emitted: usize,
    pub stage_ns: BTreeMap<&'static str, u64>,
    pub deep_hashes: BTreeMap<String, Hash128>,
    pub check_keys: BTreeMap<String, Hash128>,
    /// Per stage: the `graph` parts (`Coherence`, `InitOrder`,
    /// `HeaderCheck`) this run computed instead of reading their entries.
    pub parts_computed: BTreeMap<&'static str, usize>,
    /// Unit impl tables initialized for the shared checking/program views,
    /// once per built unit, whatever the number of bodies or solver probes.
    pub view_units: usize,
    /// The steps the check keys took over the unit graph: one per unit
    /// and per use edge, for each closure digest folded and each unit's
    /// check reads hashed, once a run (#2986).
    pub key_steps: usize,
    /// Total sort calls across the emitted and finished lists.
    #[cfg(feature = "testing")]
    pub link_sorts: usize,
    /// Linked payload bytes returned in a different allocation.
    #[cfg(feature = "testing")]
    pub copied_output_bytes: usize,
}

impl Counters {
    #[must_use]
    pub fn hit(&self, kind: &str) -> usize {
        self.hits.get(kind).copied().unwrap_or(0)
    }
    #[must_use]
    pub fn miss(&self, kind: &str) -> usize {
        self.misses.get(kind).copied().unwrap_or(0)
    }
    #[must_use]
    pub fn computed(&self, stage: &str) -> usize {
        self.parts_computed.get(stage).copied().unwrap_or(0)
    }
    /// Sorts the unit lists, so a parallel run reports like a serial one.
    pub(crate) fn sort(&mut self) {
        self.modules_checked.sort_stable();
        self.ifaces_built.sort_stable();
        self.parsed.sort_stable();
        self.tir_decoded.sort_stable();
        self.tir_decoded.dedup();
        self.bodies_owned.sort_stable();
        self.instances_owned.sort_stable();
        self.bodies_inlined.sort_stable();
        self.inlined_decoded.sort_stable();
        self.owned_decoded.sort_stable();
        // A split test link appends to this list one chunk at a time.
        // Sort the complete list once, after all chunks have joined.
        self.units_emitted.sort_stable();
        #[cfg(feature = "testing")]
        {
            self.link_sorts += 1;
        }
    }
}
