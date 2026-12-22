# Module `std.random`

Generate repeatable random numbers for simulations and tests or draw random bytes from the system.

std.random.Random  pub trait Random  The capability that supplies random numbers and bytes.
std.random.fill  pub fn fill(count: usize) -> List[u8] $ Random  Returns `count` random bytes from the system source.
std.random.SeededRandom  pub struct SeededRandom  The test `std.random.Random` provider: a seeded generator with no access to the host.
std.random.Rng  pub struct Rng  A seeded random generator.
std.random.rng  pub fn rng() -> *mut Rng $ Random  Returns a generator seeded from the `std.random.Random` capability.
