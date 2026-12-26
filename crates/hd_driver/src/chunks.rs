//! A test program's chunks (#2035, `docs/compiler/engines-and-test-runner.md`
//! §19.1): the package's running test cases, split into programs whose
//! defined functions are close to what their own cases reach. Collection
//! chooses the cuts (`selfhost/src/mono/chunks.hd`).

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
