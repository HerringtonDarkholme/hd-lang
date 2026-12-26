//! A test program's chunks (#2035, `docs/compiler/engines-and-test-runner.md`
//! §19.1): the package's running test cases, split into programs whose
//! defined functions are close to what their own cases reach. Collection
//! chooses the cuts (`selfhost/src/mono/chunks.hd`), from what [`Split`] says
//! of the cases.

use hd_base::wire::Writer;

/// What a chunk is worth, in function-instances: one defined function in
/// one case's fresh instance, the unit of per-instance work that grows with
/// a program ([`Packages::test_chunks`](crate::Packages::test_chunks)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkPrice {
    /// One more chunk's fixed cost: its collection and link, its engine
    /// compile and the worker thread that runs it.
    pub page: u64,
    /// One function every chunk links again: its collection and emission.
    pub relink: u64,
}

impl ChunkPrice {
    /// Measured on Node 26.13.1 (Apple arm64, #2035). An instance costs
    /// about 4 ns per defined function: 1.9 ns in `instantiate`, 2.1 ns in
    /// collecting its arrays. A chunk costs about 80 ms: 25 ms to collect
    /// and link it cold, 50 ms for its worker thread, 1 ms of V8 compile.
    /// A function a chunk links again costs about 30 µs: 5 µs to collect,
    /// 25 µs to emit in a build that stores no emitted unit. Wasmtime's
    /// instantiate does no work per function (50 µs a case at 2,600
    /// functions, 55 µs at 25,000), so `hd test` splits no program there.
    pub const MEASURED: Self = Self {
        page: 80_000_000 / 4,
        relink: 30_000 / 4,
    };
}

/// What collection reads to split a test program (`pkg.mono.chunks.Split`).
/// Roots are named by their places: the entry is 0, and then the extra ones.
pub(super) struct Split<'a> {
    pub(super) price: ChunkPrice,
    /// Each case's module, body and report, or `u32::MAX`, in content order.
    pub(super) cases: Vec<[u32; 3]>,
    /// Each init unit's bodies, by their places among the inits.
    pub(super) units: Vec<Vec<u32>>,
    /// The units that each unit depends on, and each module's.
    pub(super) deps: &'a [Vec<u32>],
    pub(super) groups: &'a [Vec<u32>],
    /// The roots that every chunk holds: the runtime and the host's providers.
    pub(super) base: Vec<u32>,
}

impl Split<'_> {
    pub(super) fn write(&self, w: &mut Writer) {
        fn column(w: &mut Writer, words: &[u32]) {
            w.len_of(words);
            for &word in words {
                w.u32(word);
            }
        }
        w.u64(self.price.page);
        w.u64(self.price.relink);
        w.len_of(&self.cases);
        self.cases.iter().flatten().for_each(|&word| w.u32(word));
        w.len_of(&self.units);
        for (bodies, deps) in self.units.iter().zip(self.deps) {
            column(w, bodies);
            column(w, deps);
        }
        w.len_of(self.groups);
        self.groups.iter().for_each(|group| column(w, group));
        column(w, &self.base);
    }
}
