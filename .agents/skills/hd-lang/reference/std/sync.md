# Module `std.sync`

Share data between threads with `std.sync.Arc`, atomics, locks, condition variables and one-time cells.

std.sync.Arc  pub struct Arc[T]  An owner of a `T` that several threads may hold at once.
std.sync.Weak  pub struct Weak[T]  A reference to an `std.sync.Arc`'s value that does not keep it alive.
std.sync.LoadOrdering  pub enum LoadOrdering  How an atomic load is ordered against other memory operations: `Relaxed`, `Acquire` or `SeqCst`.
std.sync.StoreOrdering  pub enum StoreOrdering  How an atomic store is ordered: `Relaxed`, `Release` or `SeqCst`.
std.sync.UpdateOrdering  pub enum UpdateOrdering  How an atomic read-modify-write is ordered: `Relaxed`, `Release`, `Acquire`, `AcqRel` or `SeqCst`.
std.sync.AtomicValue  pub trait AtomicValue < Copy  A type an `std.sync.Atomic` can hold: `bool`, `i32`, `u32`, `i64`, `u64` and `usize`.
std.sync.AtomicInt  pub trait AtomicInt < AtomicValue & Integer  An `std.sync.AtomicValue` that is an integer.
std.sync.Atomic  pub struct Atomic[T < AtomicValue]  A number or bool that threads read and change in one step each.
std.sync.Mutex  pub struct Mutex[T < Send & Sync]  A `T` that one thread at a time reads and writes, inside `lock`.
std.sync.Condvar  pub struct Condvar  A condition that threads wait for, together with a `std.sync.Mutex`, until another thread notifies it.
std.sync.Barrier  pub struct Barrier  A point that `count` threads reach before any of them goes on.
std.sync.BarrierWaitResult  pub struct BarrierWaitResult  What `std.sync.Barrier.wait` returns: whether this thread was the last to arrive.
std.sync.AsyncMutex  pub struct AsyncMutex[T]  A `T` that one task at a time reads and writes, inside `std.sync.AsyncMutex.lock`, whose body may suspend.
std.sync.OnceLock  pub struct OnceLock[T]  A value set at most once, then read in place.
std.sync.LazyLock  pub struct LazyLock[T]  A value that `init` makes on the first `get`.
std.sync.RwLock  pub struct RwLock[T]  A `T` that many threads read at once, or one thread writes.
