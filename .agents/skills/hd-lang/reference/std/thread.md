# Module `std.thread`

Threads that share one heap: `std.thread.scope` for parallel work that borrows, `background!` for work off the main thread.

std.thread.Scope  pub struct Scope['s]  The threads of one `std.thread.scope` call.
std.thread.Handle  pub struct Handle[T < Send]  A thread a `std.thread.Scope` started, which gives the value its closure returned.
std.thread.scope  pub fn scope['s, R](mut code: impl FnMut(&mut Scope['s]) -> R) -> R  Calls `code` with a new `std.thread.Scope`, waits for every thread it started, and returns what `code` returned.
std.thread.background  pub fn background![T < Send](code: fn() -> T + Send) -> T  Runs `code` on a new thread and returns its result, while the calling task waits.
